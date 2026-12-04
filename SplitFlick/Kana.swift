import Foundation

/// A key on the left-hand keypad.
struct KeyPos: Hashable {
    var row: Int
    var col: Int
}

/// One key of the left-hand keypad. `chars` holds five entries for the
/// right-hand flick: tap, ← (い), ↑ (う), → (え), ↓ (お); nil leaves a slot empty.
struct PadKey {
    let label: String
    let chars: [String?]

    init(_ entries: [String?], _ label: String) {
        self.label = label
        self.chars = entries + Array(repeating: nil, count: max(0, 5 - entries.count))
    }

    init(_ entries: String, _ label: String) {
        self.init(entries.map { String($0) }, label)
    }
}

/// Flick direction -> column of PadKey.chars.
enum Flick: Int, CaseIterable {
    case tap = 0, west, north, east, south
}

/// What the left keypad types: kana, letters or symbols, as the KANA, ALPHA
/// and SYMBOL keypads of split-flick.py. Chosen with a button, not held.
enum InputMode: String, CaseIterable, Identifiable {
    case kana = "かな"
    case alpha = "ABC"
    case symbol = "記号"
    var id: String { rawValue }

    var keypad: [[PadKey]] {
        switch self {
        case .kana: return Kana.keypad
        case .alpha: return Kana.alphaKeypad
        case .symbol: return Kana.symbolKeypad
        }
    }

    func key(_ p: KeyPos) -> PadKey { keypad[p.row][p.col] }
}

/// The keypads and the ゛ ゜ 小 / a/A rules, ported from split-flick.py.
enum Kana {
    static let rows = 4
    static let cols = 3

    static let keypad: [[PadKey]] = [
        [PadKey("あいうえお", "あ"), PadKey("かきくけこ", "か"), PadKey("さしすせそ", "さ")],
        [PadKey("たちつてと", "た"), PadKey("なにぬねの", "な"), PadKey("はひふへほ", "は")],
        [PadKey("まみむめも", "ま"), PadKey(["や", "「", "ゆ", "」", "よ"], "や"), PadKey("らりるれろ", "ら")],
        [PadKey("゛゜小ー〜", "゛゜小"), PadKey("わをんー〜", "わ"), PadKey("、。？！…", "、。")],
    ]

    /// Upper and lower case of the last letter.
    static let caseAction = "a/A"

    static let alphaKeypad: [[PadKey]] = [
        [PadKey("@#/&1", "@#/"), PadKey("abc2", "abc"), PadKey("def3", "def")],
        [PadKey("ghi4", "ghi"), PadKey("jkl5", "jkl"), PadKey("mno6", "mno")],
        [PadKey("pqrs7", "pqrs"), PadKey("tuv8", "tuv"), PadKey("wxyz9", "wxyz")],
        [PadKey([caseAction], "a/A"), PadKey(["'", "\"", "(", ")", "0"], "'\"()"), PadKey(".,?!-", ".,?!")],
    ]

    static let symbolKeypad: [[PadKey]] = [
        [PadKey("1!?@#", "1"), PadKey("2$%&*", "2"), PadKey("3+-=/", "3")],
        [PadKey("4()[]", "4"), PadKey("5{}<>", "5"), PadKey("6\\|_^", "6")],
        [PadKey(["7", "'", "\"", "`", "~"], "7"), PadKey("8:;,.", "8"), PadKey("9「」『』", "9")],
        [PadKey("・…※○×", "・"), PadKey("0→←↑↓", "0"), PadKey("♪☆♡◎△", "♪")],
    ]

    /// Entries that change the last character instead of being typed.
    static let actions: Set<String> = ["゛", "゜", "小", caseAction]
    /// The key with the actions (゛゜小 or a/A), the same in every mode.
    static let modifierKey = KeyPos(row: 3, col: 0)

    static func key(_ p: KeyPos) -> PadKey { keypad[p.row][p.col] }

    private static let cycles = [
        "かが", "きぎ", "くぐ", "けげ", "こご", "さざ", "しじ", "すず", "せぜ", "そぞ",
        "ただ", "ちぢ", "つっづ", "てで", "とど", "はばぱ", "ひびぴ", "ふぶぷ", "へべぺ",
        "ほぼぽ", "あぁ", "いぃ", "うぅゔ", "えぇ", "おぉ", "やゃ", "ゆゅ", "よょ", "わゎ",
    ].map { $0.map { String($0) } }

    private static let smallKana = Set("ぁぃぅぇぉゃゅょゎっ".map { String($0) })

    static let voiced: [String: String] = {
        var t: [String: String] = [:]
        for c in cycles where !smallKana.contains(c[1]) { t[c[0]] = c[1] }
        t["う"] = "ゔ"
        t["つ"] = "づ"
        return t
    }()

    static let semiVoiced: [String: String] = {
        var t: [String: String] = [:]
        for c in cycles where c.count == 3 && "はひふへほ".contains(c[0]) { t[c[0]] = c[2] }
        return t
    }()

    static let small: [String: String] = {
        var t: [String: String] = [:]
        for c in cycles where smallKana.contains(c[1]) { t[c[0]] = c[1] }
        return t
    }()

    private static func table(_ how: String) -> [String: String] {
        switch how {
        case "゛": return voiced
        case "゜": return semiVoiced
        default: return small
        }
    }

    private static func inverse(_ t: [String: String]) -> [String: String] {
        Dictionary(uniqueKeysWithValues: t.map { ($1, $0) })
    }

    /// The character without ゛ ゜ or 小; a letter in lower case.
    static func base(_ ch: String) -> String {
        if isLetter(ch) { return ch.lowercased() }
        var b = ch
        for t in [voiced, semiVoiced, small] { b = inverse(t)[b] ?? b }
        return b
    }

    /// Apply ゛, ゜ or 小 to ch, toggling it back if already applied; a/A
    /// swaps the case of a letter.
    static func modify(_ ch: String, _ how: String) -> String {
        if how == caseAction {
            guard isLetter(ch) else { return ch }
            return ch == ch.lowercased() ? ch.uppercased() : ch.lowercased()
        }
        let t = table(how)
        if let undone = inverse(t)[ch] { return undone }
        return t[base(ch)] ?? ch
    }

    private static func isLetter(_ ch: String) -> Bool {
        ch.count == 1 && ch.unicodeScalars.allSatisfy { $0.isASCII && $0.properties.isAlphabetic }
    }

    /// Where an entry is typed: its key and flick column (actions excluded).
    static func locate(_ ch: String, in mode: InputMode = .kana) -> (KeyPos, Flick)? {
        let keypad = mode.keypad
        for r in 0..<rows {
            for c in 0..<cols {
                if let i = keypad[r][c].chars.firstIndex(where: { $0 == ch && !actions.contains(ch) }) {
                    return (KeyPos(row: r, col: c), Flick(rawValue: i)!)
                }
            }
        }
        return nil
    }
}
