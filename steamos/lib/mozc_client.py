"""Kana-kanji conversion with Mozc through mozc_emacs_helper.

The helper reads one command per line, e.g. `(1 SendKey 5 107)`, and answers
with one S-expression per line describing Mozc's state (preedit, candidates,
committed result). Kana are sent as the romaji keys of Mozc's default table,
so the conversion behaves exactly as when typing on a keyboard.
"""

import os
import select
import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
WRAPPER = os.path.join(HERE, "mozc", "mozc-helper-wrapper")

# ------------------------------------------------------------ kana -> romaji

_BASE = {
    "あ": "a", "い": "i", "う": "u", "え": "e", "お": "o",
    "か": "ka", "き": "ki", "く": "ku", "け": "ke", "こ": "ko",
    "さ": "sa", "し": "si", "す": "su", "せ": "se", "そ": "so",
    "た": "ta", "ち": "ti", "つ": "tu", "て": "te", "と": "to",
    "な": "na", "に": "ni", "ぬ": "nu", "ね": "ne", "の": "no",
    "は": "ha", "ひ": "hi", "ふ": "hu", "へ": "he", "ほ": "ho",
    "ま": "ma", "み": "mi", "む": "mu", "め": "me", "も": "mo",
    "や": "ya", "ゆ": "yu", "よ": "yo",
    "ら": "ra", "り": "ri", "る": "ru", "れ": "re", "ろ": "ro",
    "わ": "wa", "を": "wo", "ん": "nn",
    "が": "ga", "ぎ": "gi", "ぐ": "gu", "げ": "ge", "ご": "go",
    "ざ": "za", "じ": "zi", "ず": "zu", "ぜ": "ze", "ぞ": "zo",
    "だ": "da", "ぢ": "di", "づ": "du", "で": "de", "ど": "do",
    "ば": "ba", "び": "bi", "ぶ": "bu", "べ": "be", "ぼ": "bo",
    "ぱ": "pa", "ぴ": "pi", "ぷ": "pu", "ぺ": "pe", "ぽ": "po",
    "ゔ": "vu",
    "ぁ": "xa", "ぃ": "xi", "ぅ": "xu", "ぇ": "xe", "ぉ": "xo",
    "ゃ": "xya", "ゅ": "xyu", "ょ": "xyo", "っ": "xtu", "ゎ": "xwa",
    # punctuation and symbols in Mozc's default romaji table
    "ー": "-", "、": ",", "。": ".", "？": "?", "！": "!",
    "「": "[", "」": "]", "〜": "~", "…": "z.", "・": "z/",
}


def romaji(ch):
    """Romaji keys for a kana typed on the keyboard, or None."""
    return _BASE.get(ch)


# ------------------------------------------------------------ S-expressions

class Symbol(str):
    pass


def parse_sexp(text):
    """Parse one S-expression as printed by mozc_emacs_helper.
    Lists become Python lists; a dotted pair (a . b) becomes the tuple (a, b);
    strings, integers and symbols (as Symbol) are returned as such."""
    pos = 0

    def skip():
        nonlocal pos
        while pos < len(text) and text[pos].isspace():
            pos += 1

    def atom():
        nonlocal pos
        start = pos
        while pos < len(text) and not text[pos].isspace() and text[pos] not in "()":
            pos += 1
        tok = text[start:pos]
        try:
            return int(tok)
        except ValueError:
            return Symbol(tok)

    def string():
        nonlocal pos
        pos += 1
        out = []
        while text[pos] != '"':
            if text[pos] == "\\":
                pos += 1
            out.append(text[pos])
            pos += 1
        pos += 1
        return "".join(out)

    def expr():
        nonlocal pos
        skip()
        if text[pos] == "(":
            pos += 1
            items = []
            while True:
                skip()
                if text[pos] == ")":
                    pos += 1
                    return items
                if text[pos] == "." and text[pos + 1] in " \t":
                    pos += 1
                    tail = expr()
                    skip()
                    pos += 1  # ")"
                    return (items[0], tail) if len(items) == 1 else items + [tail]
                items.append(expr())
        if text[pos] == '"':
            return string()
        return atom()

    return expr()


def alist(value):
    """[(k, v), ...] -> {k: v}; repeated keys (e.g. candidates) become lists."""
    out = {}
    if not isinstance(value, list):
        return out
    for item in value:
        if isinstance(item, tuple):
            out[str(item[0])] = item[1]
        elif isinstance(item, list) and item and isinstance(item[0], Symbol):
            out.setdefault(str(item[0]), []).append(item[1:])
    return out


# ------------------------------------------------------------------ session

class State:
    """What the keyboard needs from one Mozc reply."""

    def __init__(self, output):
        out = alist(output)
        self.consumed = out.get("consumed") == "t"
        self.result = None
        if "result" in out:
            self.result = alist(out["result"]).get("value")
        self.segments = []          # [(text, highlighted)]
        self.cursor = 0
        if "preedit" in out:
            pre = alist(out["preedit"])
            self.cursor = pre.get("cursor", 0)
            # (segment A B ...) - one key followed by every segment
            for rest in pre.get("segment", []):
                for seg in rest:
                    s = alist(seg)
                    self.segments.append((s.get("value", ""),
                                          s.get("annotation") == "highlight"))
        # Candidates are shown only while converting; while kana are being
        # typed Mozc offers suggestions, which the keyboard does not use.
        self.candidates = []        # [str]
        self.focused = None
        words = alist(out.get("all-candidate-words"))
        if words.get("category") == "conversion":
            self.focused = words.get("focused-index")
            for rest in words.get("candidates", []):
                for c in rest:
                    self.candidates.append(alist(c).get("value", ""))

    @property
    def preedit(self):
        return "".join(t for t, _ in self.segments)

    @property
    def composing(self):
        return bool(self.segments)


class Mozc:
    def __init__(self, timeout=3.0):
        self.timeout = timeout
        self.proc = subprocess.Popen(
            [WRAPPER], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, text=True, bufsize=1)
        self.event = 0
        greeting = self._readline()       # ((mozc-emacs-helper . t) ...)
        if "mozc-emacs-helper" not in greeting:
            raise RuntimeError(f"unexpected greeting: {greeting!r}")
        reply = self._call("CreateSession")
        self.session = alist(reply).get("emacs-session-id")
        if self.session is None:
            raise RuntimeError(f"cannot create a Mozc session: {reply!r}")
        self.state = State([])

    def _readline(self):
        ready, _, _ = select.select([self.proc.stdout], [], [], self.timeout)
        if not ready:
            raise TimeoutError("mozc_emacs_helper did not answer")
        line = self.proc.stdout.readline()
        if not line:
            raise RuntimeError("mozc_emacs_helper exited")
        return line

    def _call(self, *args):
        self.event += 1
        self.proc.stdin.write("(" + " ".join(str(a) for a in (self.event,) + args) + ")\n")
        self.proc.stdin.flush()
        return parse_sexp(self._readline())

    def send(self, *keys):
        """Send one key, e.g. send(107) or send("space") or send("shift", "left").
        Returns the new State."""
        reply = alist(self._call("SendKey", self.session, *keys))
        self.state = State(reply.get("output", []))
        return self.state

    def type_kana(self, ch):
        """Type one kana; returns the State after its last key, or None if
        Mozc's romaji table has no way to type it."""
        keys = romaji(ch)
        if keys is None:
            return None
        # A key may commit an earlier conversion; keep every result.
        results = []
        for k in keys:
            state = self.send(ord(k))
            if state.result:
                results.append(state.result)
        state.result = "".join(results) or None
        return state

    def type_text(self, text):
        """Put text into the preedit as it is (e.g. katakana, which the romaji
        table cannot type): a SendKey with only a key string, which Mozc's
        composer inserts unchanged. Returns the new State."""
        if '"' in text or "\\" in text or "\n" in text:
            raise ValueError(f"cannot send {text!r} as a key string")
        return self.send(f'"{text}"')

    def close(self):
        try:
            self._call("DeleteSession", self.session)
        except Exception:  # noqa: BLE001
            pass
        self.proc.terminate()
