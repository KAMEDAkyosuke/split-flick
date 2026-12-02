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

/// The kana keypad and the ゛ ゜ 小 rules, ported from split-flick.py.
enum Kana {
    static let rows = 4
    static let cols = 3

    static let keypad: [[PadKey]] = [
        [PadKey("あいうえお", "あ"), PadKey("かきくけこ", "か"), PadKey("さしすせそ", "さ")],
        [PadKey("たちつてと", "た"), PadKey("なにぬねの", "な"), PadKey("はひふへほ", "は")],
        [PadKey("まみむめも", "ま"), PadKey(["や", "「", "ゆ", "」", "よ"], "や"), PadKey("らりるれろ", "ら")],
        [PadKey("゛゜小ー〜", "゛゜小"), PadKey("わをんー〜", "わ"), PadKey("、。？！…", "、。")],
    ]

    /// Entries that change the last character instead of being typed.
    static let actions: Set<String> = ["゛", "゜", "小"]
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

    /// The character without ゛ ゜ or 小.
    static func base(_ ch: String) -> String {
        var b = ch
        for t in [voiced, semiVoiced, small] { b = inverse(t)[b] ?? b }
        return b
    }

    /// Apply ゛, ゜ or 小 to ch, toggling it back if already applied.
    static func modify(_ ch: String, _ how: String) -> String {
        let t = table(how)
        if let undone = inverse(t)[ch] { return undone }
        return t[base(ch)] ?? ch
    }

    /// Where an entry is typed: its key and flick column (actions excluded).
    static func locate(_ ch: String) -> (KeyPos, Flick)? {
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
