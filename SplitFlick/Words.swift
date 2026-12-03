import Foundation

/// A word to type, in hiragana, one entry per character. `display` is how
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
            let ch = String(c)
            return (("ぁ"..."ゖ").contains(ch) || ch == "ー")
                && (Kana.locate(ch) ?? Kana.locate(Kana.base(ch))) != nil
        }
    }
}

enum Words {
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
