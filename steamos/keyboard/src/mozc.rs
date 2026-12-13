//! Kana-kanji conversion with Mozc through mozc_emacs_helper.
//!
//! The helper reads one command per line, e.g. `(1 SendKey 5 107)`, and
//! answers with one S-expression per line describing Mozc's state (preedit,
//! candidates, committed result). Kana are sent as the romaji keys of Mozc's
//! default table, so the conversion behaves exactly as when typing on a
//! keyboard; katakana, which the table cannot type, are sent as key strings.

use std::error::Error;
use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

// ------------------------------------------------------------ kana -> romaji

/// Romaji keys for a kana typed on the keyboard, or None.
pub fn romaji(ch: &str) -> Option<&'static str> {
    Some(match ch {
        "あ" => "a", "い" => "i", "う" => "u", "え" => "e", "お" => "o",
        "か" => "ka", "き" => "ki", "く" => "ku", "け" => "ke", "こ" => "ko",
        "さ" => "sa", "し" => "si", "す" => "su", "せ" => "se", "そ" => "so",
        "た" => "ta", "ち" => "ti", "つ" => "tu", "て" => "te", "と" => "to",
        "な" => "na", "に" => "ni", "ぬ" => "nu", "ね" => "ne", "の" => "no",
        "は" => "ha", "ひ" => "hi", "ふ" => "hu", "へ" => "he", "ほ" => "ho",
        "ま" => "ma", "み" => "mi", "む" => "mu", "め" => "me", "も" => "mo",
        "や" => "ya", "ゆ" => "yu", "よ" => "yo",
        "ら" => "ra", "り" => "ri", "る" => "ru", "れ" => "re", "ろ" => "ro",
        "わ" => "wa", "を" => "wo", "ん" => "nn",
        "が" => "ga", "ぎ" => "gi", "ぐ" => "gu", "げ" => "ge", "ご" => "go",
        "ざ" => "za", "じ" => "zi", "ず" => "zu", "ぜ" => "ze", "ぞ" => "zo",
        "だ" => "da", "ぢ" => "di", "づ" => "du", "で" => "de", "ど" => "do",
        "ば" => "ba", "び" => "bi", "ぶ" => "bu", "べ" => "be", "ぼ" => "bo",
        "ぱ" => "pa", "ぴ" => "pi", "ぷ" => "pu", "ぺ" => "pe", "ぽ" => "po",
        "ゔ" => "vu",
        "ぁ" => "xa", "ぃ" => "xi", "ぅ" => "xu", "ぇ" => "xe", "ぉ" => "xo",
        "ゃ" => "xya", "ゅ" => "xyu", "ょ" => "xyo", "っ" => "xtu", "ゎ" => "xwa",
        // punctuation and symbols in Mozc's default romaji table
        "ー" => "-", "、" => ",", "。" => ".", "？" => "?", "！" => "!",
        "「" => "[", "」" => "]", "〜" => "~", "…" => "z.", "・" => "z/",
        _ => return None,
    })
}

// ------------------------------------------------------------ S-expressions

#[derive(Debug, PartialEq)]
pub enum Sexp {
    List(Vec<Sexp>),
    /// a dotted pair (a . b)
    Pair(Box<Sexp>, Box<Sexp>),
    Str(String),
    Int(i64),
    Sym(String),
}

impl Sexp {
    fn name(&self) -> Option<String> {
        match self {
            Sexp::Sym(s) | Sexp::Str(s) => Some(s.clone()),
            Sexp::Int(i) => Some(i.to_string()),
            _ => None,
        }
    }

    fn str(&self) -> Option<&str> {
        match self {
            Sexp::Str(s) | Sexp::Sym(s) => Some(s),
            _ => None,
        }
    }

    fn int(&self) -> Option<i64> {
        match self {
            Sexp::Int(i) => Some(*i),
            _ => None,
        }
    }
}

/// Parse one S-expression as printed by mozc_emacs_helper.
pub fn parse_sexp(text: &str) -> Result<Sexp> {
    struct P {
        cs: Vec<char>,
        pos: usize,
    }
    impl P {
        fn peek(&self) -> Result<char> {
            self.cs.get(self.pos).copied().ok_or_else(|| "unexpected end".into())
        }
        fn skip(&mut self) {
            while self.cs.get(self.pos).is_some_and(|c| c.is_whitespace()) {
                self.pos += 1;
            }
        }
        fn expr(&mut self) -> Result<Sexp> {
            self.skip();
            match self.peek()? {
                '(' => {
                    self.pos += 1;
                    let mut items = Vec::new();
                    loop {
                        self.skip();
                        let c = self.peek()?;
                        if c == ')' {
                            self.pos += 1;
                            return Ok(Sexp::List(items));
                        }
                        if c == '.' && matches!(self.cs.get(self.pos + 1), Some(' ' | '\t')) {
                            self.pos += 1;
                            let tail = self.expr()?;
                            self.skip();
                            self.pos += 1; // ")"
                            return Ok(if items.len() == 1 {
                                Sexp::Pair(Box::new(items.pop().unwrap()), Box::new(tail))
                            } else {
                                items.push(tail);
                                Sexp::List(items)
                            });
                        }
                        items.push(self.expr()?);
                    }
                }
                '"' => {
                    self.pos += 1;
                    let mut out = String::new();
                    loop {
                        let mut c = self.peek()?;
                        if c == '"' {
                            break;
                        }
                        if c == '\\' {
                            self.pos += 1;
                            c = self.peek()?;
                        }
                        out.push(c);
                        self.pos += 1;
                    }
                    self.pos += 1;
                    Ok(Sexp::Str(out))
                }
                _ => {
                    let start = self.pos;
                    while self.cs.get(self.pos).is_some_and(|&c| !c.is_whitespace() && c != '(' && c != ')') {
                        self.pos += 1;
                    }
                    let tok: String = self.cs[start..self.pos].iter().collect();
                    Ok(tok.parse().map(Sexp::Int).unwrap_or(Sexp::Sym(tok)))
                }
            }
        }
    }
    P { cs: text.chars().collect(), pos: 0 }.expr()
}

/// An association list: (k . v) pairs, and (k A B ...) groups whose repeats
/// (e.g. candidates) are kept together.
#[derive(Default)]
struct Alist<'a> {
    pairs: Vec<(String, &'a Sexp)>,
    groups: Vec<(String, &'a [Sexp])>,
}

impl<'a> Alist<'a> {
    fn of(value: Option<&'a Sexp>) -> Alist<'a> {
        let mut out = Alist::default();
        let Some(Sexp::List(items)) = value else { return out };
        for item in items {
            match item {
                Sexp::Pair(k, v) => {
                    if let Some(k) = k.name() {
                        out.pairs.push((k, v));
                    }
                }
                Sexp::List(l) => {
                    if let Some(Sexp::Sym(k)) = l.first() {
                        out.groups.push((k.clone(), &l[1..]));
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn get(&self, key: &str) -> Option<&'a Sexp> {
        self.pairs.iter().rev().find(|(k, _)| k == key).map(|(_, v)| *v)
    }

    fn group(&self, key: &str) -> impl Iterator<Item = &'a Sexp> + '_ {
        let key = key.to_string();
        self.groups.iter().filter(move |(k, _)| *k == key).flat_map(|(_, rest)| rest.iter())
    }
}

// ------------------------------------------------------------------ session

/// What the keyboard needs from one Mozc reply.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub result: Option<String>,
    /// (text, highlighted)
    pub segments: Vec<(String, bool)>,
    pub cursor: usize,
    /// While converting, the conversions of the focused segment; while kana
    /// are being typed, Mozc's suggestions (no focus), and after ↓ the
    /// predictions, as a phone keyboard shows them.
    pub candidates: Vec<String>,
    /// Mozc's IDs of the candidates, for submit()
    pub ids: Vec<i32>,
    pub focused: Option<usize>,
}

impl State {
    fn from_output(output: Option<&Sexp>) -> State {
        let out = Alist::of(output);
        let mut st = State {
            result: Alist::of(out.get("result")).get("value").and_then(Sexp::str).map(String::from),
            ..State::default()
        };
        let pre = Alist::of(out.get("preedit"));
        st.cursor = pre.get("cursor").and_then(Sexp::int).unwrap_or(0) as usize;
        for seg in pre.group("segment") {
            let s = Alist::of(Some(seg));
            st.segments.push((
                s.get("value").and_then(Sexp::str).unwrap_or("").to_string(),
                s.get("annotation").and_then(Sexp::str) == Some("highlight"),
            ));
        }
        let words = Alist::of(out.get("all-candidate-words"));
        if matches!(words.get("category").and_then(Sexp::str), Some("conversion" | "suggestion" | "prediction")) {
            st.focused = words.get("focused-index").and_then(Sexp::int).map(|i| i as usize);
            for c in words.group("candidates") {
                let c = Alist::of(Some(c));
                st.candidates.push(c.get("value").and_then(Sexp::str).unwrap_or("").to_string());
                st.ids.push(c.get("id").and_then(Sexp::int).unwrap_or(0) as i32);
            }
        }
        st
    }

    pub fn preedit(&self) -> String {
        self.segments.iter().map(|(t, _)| t.as_str()).collect()
    }

    pub fn composing(&self) -> bool {
        !self.segments.is_empty()
    }

    pub fn converting(&self) -> bool {
        self.segments.iter().any(|(_, hl)| *hl)
    }
}

pub struct Mozc {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    buf: Vec<u8>,
    event: u64,
    session: i64,
    timeout: Duration,
}

impl Mozc {
    pub fn new(wrapper: &Path) -> Result<Mozc> {
        let mut cmd = Command::new(wrapper);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // The keyboard blocks SIGINT/SIGTERM to read them from a signalfd;
        // the helper must not inherit that.
        unsafe {
            cmd.pre_exec(|| {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let mut m = Mozc {
            child, stdin, stdout, buf: Vec::new(), event: 0, session: 0,
            timeout: Duration::from_secs(3),
        };
        let greeting = m.read_line()?; // ((mozc-emacs-helper . t) ...)
        if !greeting.contains("mozc-emacs-helper") {
            return Err(format!("unexpected greeting: {greeting:?}").into());
        }
        let reply = m.call(&["CreateSession"])?;
        m.session = Alist::of(Some(&reply)).get("emacs-session-id").and_then(Sexp::int)
            .ok_or_else(|| format!("cannot create a Mozc session: {reply:?}"))?;
        Ok(m)
    }

    fn read_line(&mut self) -> Result<String> {
        let deadline = Instant::now() + self.timeout;
        loop {
            if let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                return Ok(String::from_utf8_lossy(&line).into_owned());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let mut pfd = libc::pollfd { fd: self.stdout.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            let r = unsafe { libc::poll(&mut pfd, 1, left.as_millis() as i32) };
            if r == 0 {
                return Err("mozc_emacs_helper did not answer".into());
            }
            if r < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e.into());
            }
            let mut tmp = [0u8; 16384];
            let n = self.stdout.read(&mut tmp)?;
            if n == 0 {
                return Err("mozc_emacs_helper exited".into());
            }
            self.buf.extend_from_slice(&tmp[..n]);
        }
    }

    fn call(&mut self, args: &[&str]) -> Result<Sexp> {
        self.event += 1;
        let line = format!("({} {})\n", self.event, args.join(" "));
        self.stdin.write_all(line.as_bytes())?;
        self.stdin.flush()?;
        parse_sexp(&self.read_line()?)
    }

    /// Send one key, e.g. send(&["107"]) or send(&["space"]) or
    /// send(&["shift", "left"]). Returns the new State.
    pub fn send(&mut self, keys: &[&str]) -> Result<State> {
        let session = self.session.to_string();
        let mut args = vec!["SendKey", &session];
        args.extend_from_slice(keys);
        let reply = self.call(&args)?;
        Ok(State::from_output(Alist::of(Some(&reply)).get("output")))
    }

    /// Commit the candidate with Mozc's ID id, such as one of the next words
    /// Mozc suggests right after a commit, which no key reaches (our patch of
    /// mozc_emacs_helper, lib/mozc/split-flick.patch).
    pub fn submit(&mut self, id: i32) -> Result<State> {
        let (session, id) = (self.session.to_string(), id.to_string());
        let reply = self.call(&["SubmitCandidate", &session, &id])?;
        Ok(State::from_output(Alist::of(Some(&reply)).get("output")))
    }

    /// Type one kana; returns the State after its last key, or None if Mozc's
    /// romaji table has no way to type it.
    pub fn type_kana(&mut self, ch: &str) -> Result<Option<State>> {
        let Some(keys) = romaji(ch) else { return Ok(None) };
        // A key may commit an earlier conversion; keep every result.
        let mut results = String::new();
        let mut state = State::default();
        for k in keys.bytes() {
            state = self.send(&[&k.to_string()])?;
            if let Some(r) = &state.result {
                results.push_str(r);
            }
        }
        state.result = (!results.is_empty()).then_some(results);
        Ok(Some(state))
    }

    /// Put text into the preedit as it is (e.g. katakana, which the romaji
    /// table cannot type): a SendKey with only a key string, which Mozc's
    /// composer inserts unchanged.
    pub fn type_text(&mut self, text: &str) -> Result<State> {
        if text.contains(['"', '\\', '\n']) {
            return Err(format!("cannot send {text:?} as a key string").into());
        }
        self.send(&[&format!("\"{text}\"")])
    }
}

impl Drop for Mozc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sexp() {
        assert_eq!(parse_sexp("(a . 1)").unwrap(),
                   Sexp::Pair(Box::new(Sexp::Sym("a".into())), Box::new(Sexp::Int(1))));
        assert_eq!(parse_sexp(r#"("a\"b" -2 x)"#).unwrap(),
                   Sexp::List(vec![Sexp::Str("a\"b".into()), Sexp::Int(-2), Sexp::Sym("x".into())]));
    }

    #[test]
    fn reply() {
        let line = r#"((emacs-event-id . 15)(emacs-session-id . 1)(output . ((id . "1")(mode . hiragana)(consumed . t)(preedit . ((cursor . 8)(segment ((annotation . highlight)(value . "ゲームを")(value-length . 4)(key . "げーむを"))((annotation . underline)(value . "始める")(value-length . 3)(key . "はじめる")))(highlighted-position . 0)(is-toggleable . nil)))(candidate-window . ((size . 2)))(all-candidate-words . ((candidates ((id . 0)(index . 0)(value . "ゲームを"))((id . 1)(index . 1)(value . "げーむを")))(focused-index . 0)(category . conversion))))))"#;
        let reply = parse_sexp(line).unwrap();
        let st = State::from_output(Alist::of(Some(&reply)).get("output"));
        assert_eq!(st.preedit(), "ゲームを始める");
        assert_eq!(st.segments[0], ("ゲームを".to_string(), true));
        assert!(st.converting());
        assert_eq!(st.cursor, 8);
        assert_eq!(st.candidates, ["ゲームを", "げーむを"]);
        assert_eq!(st.focused, Some(0));
        assert_eq!(st.result, None);

        // While typing: suggestions, none focused.
        let line = r#"((emacs-event-id . 8)(emacs-session-id . 1)(output . ((id . "1")(mode . hiragana)(consumed . t)(preedit . ((cursor . 5)(segment ((annotation . underline)(value . "いっしょに")(value-length . 5)))))(candidate-window . ((size . 2)))(all-candidate-words . ((candidates ((id . 0)(index . 0)(value . "一緒に"))((id . 1)(index . 1)(value . "いっしょにとれーにんぐ")))(category . suggestion))))))"#;
        let reply = parse_sexp(line).unwrap();
        let st = State::from_output(Alist::of(Some(&reply)).get("output"));
        assert_eq!(st.candidates, ["一緒に", "いっしょにとれーにんぐ"]);
        assert_eq!(st.ids, [0, 1]);
        assert_eq!(st.focused, None);
        assert!(!st.converting());

        let line = r#"((emacs-event-id . 16)(emacs-session-id . 1)(output . ((id . "1")(mode . hiragana)(consumed . t)(result . ((type . string)(value . "ゲームを始める")(key . "げーむをはじめる"))))))"#;
        let st = State::from_output(Alist::of(Some(&parse_sexp(line).unwrap())).get("output"));
        assert_eq!(st.result.as_deref(), Some("ゲームを始める"));
        assert!(!st.composing());
    }
}
