//! What the keys type, and how trackpad and stick positions are read.

use std::sync::OnceLock;

/// Entries that change the last character instead of being typed.
pub const CASE: &str = "a/A";
pub const ENTER: &str = "\n";
/// The engine turns ENTER and BACKSPACE into key presses.
pub const BACKSPACE: &str = "\x08";

pub fn is_action(entry: &str) -> bool {
    matches!(entry, "゛" | "゜" | "小" | CASE)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Kana,
    Alpha,
    Symbol,
}

/// A key of the left-hand keypad: five entries for the right hand (tap, or up
/// on the hexagon, then ← い ↑ う → え ↓ お, clockwise on the hexagon), None
/// leaving a slot empty.
pub struct Key {
    pub chars: [Option<&'static str>; 5],
    pub label: &'static str,
}

pub const PAD_COLS: usize = 3;
pub const PAD_ROWS: usize = 4;
pub type Keypad = Vec<Vec<Key>>;

fn key(entries: &'static str, label: &'static str) -> Key {
    let parts: Vec<&'static str> = entries.char_indices()
        .map(|(i, c)| &entries[i..i + c.len_utf8()])
        .collect();
    keyv(&parts, label)
}

fn keyv(entries: &[&'static str], label: &'static str) -> Key {
    let mut chars = [None; 5];
    for (slot, e) in chars.iter_mut().zip(entries) {
        *slot = Some(*e);
    }
    Key { chars, label }
}

pub fn keypad(mode: Mode) -> &'static Keypad {
    static KANA: OnceLock<Keypad> = OnceLock::new();
    static ALPHA: OnceLock<Keypad> = OnceLock::new();
    static SYMBOL: OnceLock<Keypad> = OnceLock::new();
    match mode {
        Mode::Kana => KANA.get_or_init(|| vec![
            vec![key("あいうえお", "あ"), key("かきくけこ", "か"), key("さしすせそ", "さ")],
            vec![key("たちつてと", "た"), key("なにぬねの", "な"), key("はひふへほ", "は")],
            vec![key("まみむめも", "ま"), keyv(&["や", "「", "ゆ", "」", "よ"], "や"),
                 key("らりるれろ", "ら")],
            vec![key("゛゜小ー〜", "゛゜"), key("わをんー〜", "わ"), key("、。？！…", "、。")],
        ]),
        Mode::Alpha => ALPHA.get_or_init(|| vec![
            vec![key("@#/&1", "@#/"), key("abc2", "abc"), key("def3", "def")],
            vec![key("ghi4", "ghi"), key("jkl5", "jkl"), key("mno6", "mno")],
            vec![key("pqrs7", "pqrs"), key("tuv8", "tuv"), key("wxyz9", "wxyz")],
            vec![keyv(&[CASE], "a/A"), keyv(&["'", "\"", "(", ")", "0"], "'\"()"),
                 key(".,?!-", ".,?!")],
        ]),
        Mode::Symbol => SYMBOL.get_or_init(|| vec![
            vec![key("1!?@#", "1"), key("2$%&*", "2"), key("3+-=/", "3")],
            vec![key("4()[]", "4"), key("5{}<>", "5"), key("6\\|_^", "6")],
            vec![keyv(&["7", "'", "\"", "`", "~"], "7"), key("8:;,.", "8"),
                 key("9「」『』", "9")],
            vec![key("・…※○×", "・"), key("0→←↑↓", "0"), key("♪☆♡◎△", "♪")],
        ]),
    }
}

// ------------------------------------------------------------ ゛ ゜ 小

/// X and the ゛゜小 key cycle through these.
const CYCLES: &[&str] = &[
    "かが", "きぎ", "くぐ", "けげ", "こご", "さざ", "しじ", "すず", "せぜ", "そぞ",
    "ただ", "ちぢ", "つっづ", "てで", "とど", "はばぱ", "ひびぴ", "ふぶぷ", "へべぺ",
    "ほぼぽ", "あぁ", "いぃ", "うぅゔ", "えぇ", "おぉ", "やゃ", "ゆゅ", "よょ", "わゎ",
];
const SMALLS: &str = "ぁぃぅぇぉゃゅょゎっ";

fn cycles() -> impl Iterator<Item = Vec<char>> {
    CYCLES.iter().map(|c| c.chars().collect())
}

/// The next character in its cycle, if it has one.
pub fn next_in_cycle(ch: char) -> Option<char> {
    cycles().find_map(|c| c.iter().position(|&x| x == ch).map(|i| c[(i + 1) % c.len()]))
}

fn table(how: &str) -> Vec<(char, char)> {
    match how {
        "゛" => {
            let mut t: Vec<_> = cycles().filter(|p| !SMALLS.contains(p[1]))
                .map(|p| (p[0], p[1])).collect();
            t.push(('う', 'ゔ'));
            t.push(('つ', 'づ'));
            t
        }
        "゜" => cycles().filter(|p| p.len() == 3 && "はひふへほ".contains(p[0]))
            .map(|p| (p[0], p[2])).collect(),
        "小" => cycles().filter(|p| SMALLS.contains(p[1])).map(|p| (p[0], p[1])).collect(),
        _ => Vec::new(),
    }
}

/// Apply ゛, ゜ or 小 to ch, toggling it back if already applied.
pub fn modify(ch: char, how: &str) -> char {
    let t = table(how);
    if let Some(&(base, _)) = t.iter().find(|&&(_, v)| v == ch) {
        return base; // already applied: undo
    }
    let mut base = ch;
    for other in ["゛", "゜", "小"] {
        if let Some(&(b, _)) = table(other).iter().find(|&&(_, v)| v == base) {
            base = b;
        }
    }
    t.iter().find(|&&(k, _)| k == base).map_or(ch, |&(_, v)| v)
}

// ------------------------------------------------------------ kana and case

/// Hiragana in text as katakana.
pub fn katakana(text: &str) -> String {
    text.chars().map(|c| if ('ぁ'..='ゖ').contains(&c) {
        char::from_u32(c as u32 + 0x60).unwrap_or(c)
    } else { c }).collect()
}

/// Katakana in text as hiragana.
pub fn hiragana(text: &str) -> String {
    text.chars().map(|c| if ('ァ'..='ヶ').contains(&c) {
        char::from_u32(c as u32 - 0x60).unwrap_or(c)
    } else { c }).collect()
}

pub fn is_katakana(text: &str) -> bool {
    hiragana(text) != text
}

pub fn swapcase(text: &str) -> String {
    text.chars().flat_map(|c| -> Vec<char> {
        if c.is_lowercase() { c.to_uppercase().collect() }
        else if c.is_uppercase() { c.to_lowercase().collect() }
        else { vec![c] }
    }).collect()
}

/// What an entry types (or shows) while R1 is held.
pub fn shifted(entry: &str, mode: Mode) -> String {
    if is_action(entry) {
        return entry.to_string();
    }
    match mode {
        Mode::Kana => katakana(entry),
        Mode::Alpha => entry.to_uppercase(),
        Mode::Symbol => entry.to_string(),
    }
}

/// How an entry is drawn on the right-hand cross or hexagon.
pub fn shown(entry: Option<&str>) -> &str {
    match entry {
        None => "",
        Some(" ") => "␣",
        Some(ENTER) => "⏎",
        Some(e) => e,
    }
}

// ------------------------------------------------------------ positions

pub type Point = (f64, f64);

/// Raw trackpad coordinates -> (fx, fy) in 0..1, origin top left.
/// x grows to the right and y grows upwards, like the sticks.
pub fn pad_position(x: i32, y: i32) -> Point {
    let fx = (x as f64 + 32768.0) / 65536.0;
    let fy = (32767.0 - y as f64) / 65536.0;
    (fx.clamp(0.0, 0.999), fy.clamp(0.0, 0.999))
}

/// Like pad_position, scaled so the middle span (0..1) covers 0..1: only the
/// middle of the left trackpad is spread over the keypad (the outer edges
/// count as the outermost keys), so small thumb movements move between keys.
pub fn left_pad_position(x: i32, y: i32, span: f64) -> Point {
    let m = (1.0 - span) / 2.0;
    let (fx, fy) = pad_position(x, y);
    let f = |v: f64| ((v - m) / span).clamp(0.0, 0.999);
    (f(fx), f(fy))
}

/// Keep the current key until the thumb is this far (fraction of a key) past
/// its edge, so a thumb resting on a border does not flicker between keys.
const PAD_HYSTERESIS: f64 = 0.15;

/// (fx, fy) -> (row, col) on the keypad, with hysteresis around current.
pub fn pad_key(fx: f64, fy: f64, current: Option<(usize, usize)>) -> (usize, usize) {
    if let Some((r, c)) = current {
        let (r, c, m) = (r as f64, c as f64, PAD_HYSTERESIS);
        let (cols, rows) = (PAD_COLS as f64, PAD_ROWS as f64);
        if (c - m) / cols <= fx && fx < (c + 1.0 + m) / cols
            && (r - m) / rows <= fy && fy < (r + 1.0 + m) / rows {
            return current.unwrap();
        }
    }
    ((fy * PAD_ROWS as f64) as usize, (fx * PAD_COLS as f64) as usize)
}

/// Right stick: six sectors clockwise from up; sector i types column i of the
/// row, and sector 5 (upper left) is left empty.
pub const HEX_SECTORS: usize = 6;
pub const EMPTY_SECTOR: usize = 5;

/// Stick position -> None (centre) or sector 0..5, clockwise from up.
pub fn hex_sector(x: i32, y: i32) -> Option<usize> {
    let (x, y) = (x as f64, y as f64);
    if x.hypot(y) < 20000.0 {
        return None;
    }
    let a = y.atan2(x).to_degrees(); // 0 = right, 90 = up
    Some((((90.0 - a) / 60.0).round_ties_even() as i64).rem_euclid(HEX_SECTORS as i64) as usize)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    C,
    W,
    N,
    E,
    S,
}

/// Stick position -> centre or one of four directions (y positive = up).
pub fn direction(x: f64, y: f64, dead: f64) -> Dir {
    if x.hypot(y) < dead {
        return Dir::C;
    }
    let a = y.atan2(x).to_degrees().rem_euclid(360.0); // 0 = right, 90 = up
    [Dir::E, Dir::N, Dir::W, Dir::S][(((a + 45.0) / 90.0).floor() as usize) % 4]
}

/// A right trackpad slide shorter than this (fraction of the pad width) is a tap.
const FLICK_MIN: f64 = 0.12;

/// Tap (centre) or the direction of a flick, from pad_position points.
pub fn flick_direction(start: Point, end: Point) -> Dir {
    let (dx, dy) = (end.0 - start.0, start.1 - end.1); // dy positive = up
    if dx.hypot(dy) < FLICK_MIN {
        return Dir::C;
    }
    direction(dx, dy, 0.0)
}

/// Right trackpad flick: direction -> column, a tap is column 0.
pub fn flick_column(d: Dir) -> usize {
    match d {
        Dir::C => 0,
        Dir::W => 1,
        Dir::N => 2,
        Dir::E => 3,
        Dir::S => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kana_conversions() {
        assert_eq!(katakana("ゔぁっきゅーん、ゖ"), "ヴァッキューン、ヶ");
        assert_eq!(hiragana("ヴァッキューン、ヶ"), "ゔぁっきゅーん、ゖ");
        assert_eq!(swapcase("aB1"), "Ab1");
    }

    #[test]
    fn shift() {
        let row: Vec<String> = keypad(Mode::Kana)[0][1].chars.iter()
            .map(|c| shifted(c.unwrap(), Mode::Kana)).collect();
        assert_eq!(row, ["カ", "キ", "ク", "ケ", "コ"]);
        assert_eq!(shifted("゛", Mode::Kana), "゛");
        assert_eq!(shifted("a", Mode::Alpha), "A");
        assert_eq!(shifted(CASE, Mode::Alpha), CASE);
        assert_eq!(shifted("!", Mode::Symbol), "!");
    }

    #[test]
    fn modifiers() {
        assert_eq!(modify('か', "゛"), 'が');
        assert_eq!(modify('が', "゛"), 'か');
        assert_eq!(modify('は', "゜"), 'ぱ');
        assert_eq!(modify('ば', "゜"), 'ぱ');
        assert_eq!(modify('つ', "小"), 'っ');
        assert_eq!(modify('づ', "小"), 'っ');
        assert_eq!(modify('う', "゛"), 'ゔ');
        assert_eq!(modify('ん', "゛"), 'ん');
        assert_eq!(next_in_cycle('は'), Some('ば'));
        assert_eq!(next_in_cycle('ぱ'), Some('は'));
        assert_eq!(next_in_cycle('ん'), None);
    }

    #[test]
    fn keypads() {
        for m in [Mode::Kana, Mode::Alpha, Mode::Symbol] {
            let k = keypad(m);
            assert_eq!(k.len(), PAD_ROWS);
            assert!(k.iter().all(|r| r.len() == PAD_COLS));
        }
        assert_eq!(keypad(Mode::Kana)[2][1].chars[1], Some("「"));
        assert_eq!(keypad(Mode::Alpha)[0][1].chars[4], None);
    }

    #[test]
    fn positions() {
        assert_eq!(pad_position(-32768, 32767), (0.0, 0.0));
        assert_eq!(pad_position(32767, -32768), (0.999, 0.999));
        assert_eq!(left_pad_position(0, 0, 0.5).0, 0.5);
        assert_eq!(left_pad_position(-16384, 0, 0.5).0, 0.0);
        assert_eq!(pad_key(0.1, 0.1, None), (0, 0));
        assert_eq!(pad_key(0.35, 0.1, Some((0, 0))), (0, 0));
        assert_eq!(pad_key(0.40, 0.1, Some((0, 0))), (0, 1));
        assert_eq!(hex_sector(0, 0), None);
        assert_eq!(hex_sector(0, 30000), Some(0));
        assert_eq!(hex_sector(30000, 0), Some(2)); // 1.5 rounds to even
        assert_eq!(hex_sector(-30000, 10000), Some(5));
        assert_eq!(hex_sector(-30000, -10000), Some(4));
        assert_eq!(hex_sector(-20000, 25000), Some(5));
        assert_eq!(direction(-30000.0, 0.0, 20000.0), Dir::W);
        assert_eq!(direction(0.0, 30000.0, 20000.0), Dir::N);
        assert_eq!(flick_direction((0.5, 0.5), (0.55, 0.5)), Dir::C);
        assert_eq!(flick_direction((0.5, 0.5), (0.5, 0.2)), Dir::N);
        assert_eq!(flick_direction((0.5, 0.5), (0.2, 0.52)), Dir::W);
    }
}
