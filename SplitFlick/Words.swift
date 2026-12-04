import Foundation

/// A word to type (in hiragana, letters or symbols), one entry per character. `display` is how
/// it is written (with kanji or katakana), shown beside it when there is one.
struct Prompt: Hashable {
    let reading: [String]
    let display: String?

    init(_ reading: String, display: String? = nil) {
        self.reading = reading.map { String($0) }
        self.display = display == reading ? nil : display
    }

    static func == (a: Prompt, b: Prompt) -> Bool { a.reading == b.reading }
    func hash(into h: inout Hasher) { h.combine(reading) }

    /// Whether every character is hiragana or ー and on the keypad, directly
    /// or through ゛ ゜ 小.
    static func typeable(_ reading: String) -> Bool {
        !reading.isEmpty && reading.allSatisfy { c in
            ("ぁ"..."ゖ").contains(String(c)) || c == "ー"
        } && typeable(reading, in: .kana)
    }

    /// Whether every character is on the mode's keypad, directly or through
    /// ゛ ゜ 小 or a/A.
    static func typeable(_ reading: String, in mode: InputMode) -> Bool {
        !reading.isEmpty && reading.allSatisfy { c in
            let ch = String(c)
            return (Kana.locate(ch, in: mode) ?? Kana.locate(Kana.base(ch), in: mode)) != nil
        }
    }
}

enum Words {
    static func of(_ mode: InputMode) -> [Prompt] {
        switch mode {
        case .kana: return all
        case .alpha: return alpha
        case .symbol: return symbol
        }
    }

    /// Diablo IV names and chat in letters (a/A for capitals), with the
    /// digits and signs of the ABC keypad.
    static let alpha: [Prompt] = [
        "Diablo", "Lilith", "Mephisto", "Inarius", "Sanctuary", "Helltide", "Nightmare",
        "Paragon", "Mythic", "Legendary", "Unique", "Aspect", "Glyph", "Tempering",
        "Masterwork", "Obol", "Barbarian", "Sorcerer", "Necromancer", "Rogue", "Druid",
        "Spiritborn", "Pit100", "D4", "T4", "x2", "gg", "ggwp", "gg!", "afk", "brb",
        "lfg", "ty", "thx", "np", "wtb", "wts", "lol", "ok", "omw", "inv?", "pls",
        "nice!", "rdy", "go!", "wait", "boss?", "Season7", "World-Boss", "\"Uber\"",
        "(afk)", "can't", "don't", "Hi!", "OK", "@party", "#1", "1/2", "a&b",
    ].map { Prompt($0) }

    /// Digits, emoticons and signs of the symbol keypad.
    static let symbol: [Prompt] = [
        "100%", "(^^)", "(^_^)", "^^;", "(*^^*)", "1/4", "3/4", "#1", "@2", "+100",
        "-50%", "5:00", "12:30", "99+", "<3", "!?", "!!", "1+1=2", "[1]", "{2}", "※",
        "○×", "→", "←↑", "↑↓", "♪", "☆☆☆", "♡", "◎", "△", "&", "$20", "~", "`",
        "『1』", "「2」", "…", "8:2", "1-0", "3.14", "6|9", "^_^", ";;", "*", "1,000",
        "\"5\"", "'7'", "<>", "(@_@)", "=^^=", "\\100", "・・・", "♪♪", "☆5",
    ].map { Prompt($0) }

    static let all: [Prompt] = [
        "でぃあぶろ", "りりす", "めふぃすと", "いなりうす", "さんくちゅありー", "でゅりえる",
        "あんだりえる", "べりある", "ぐりごいれ", "ばーばりあん", "そーさらー", "ねくろまんさー",
        "ろーぐ", "どるいど", "すぴりっとぼーん", "へるたいど", "ないとめあだんじょん", "ないとめあしぎる",
        "ぴっと", "あんだーしてぃ", "わーるどぼす", "わーるどてぃあ", "とーめんと", "しーずん",
        "ばとるぱす", "れじぇんだりー", "ゆにーく", "みしっく", "あすぺくと", "ぱらごん",
        "ぐりふ", "てんぱー", "ますたーわーく", "えんちゃんと", "ぐれーたーあふぃっくす", "あいてむぱわー",
        "ういすぱー", "ようさい", "だんじょん", "ぽーしょん", "てれぽーと", "ごーるど",
        "おぼる", "くーるだうん", "くりてぃかる", "びるど", "まうんと", "とれーど",
        "くらん", "よろしくおねがいします", "よろです", "おつかれさまでした", "おつです", "ありがとうございます",
        "あざす", "ないす", "ないすどろっぷ", "どんまい", "ちょっとまって", "りせきします",
        "もどりました", "いきます", "さきいきます", "まってます", "ぱーてぃーぼしゅう", "さんかしていいですか",
        "ぼすいきますか", "ふっかつおねがい", "しにました", "たすかりました", "どろっぷきた", "ゆにーくでた",
        "みしっくでた", "ぎりぎり", "ぜんめつ", "あとひとり", "ぐっじょぶ", "おみごと",
        "ぐっどらっく", "がんばりましょう", "またあそびましょう", "ふれんどいいですか", "まちにもどる",
    ].map { Prompt($0) }
}
