import Foundation

/// A word to type, in hiragana, one entry per character.
struct Prompt: Equatable {
    let reading: [String]

    init(_ reading: String) {
        self.reading = reading.map { String($0) }
    }
}

enum Words {
    static let all: [Prompt] = [
        "すし", "てんぷら", "みそしる", "おちゃ", "ぎゅうにゅう", "りんご", "みかん", "ぶどう",
        "いちご", "すいか", "もも", "れもん", "うどん", "そば", "ぎょうざ", "やきとり",
        "おこのみやき", "たこやき", "あさごはん", "べんとう", "とうきょう", "おおさか", "きょうと", "ほっかいどう",
        "おきなわ", "ふじさん", "しんかんせん", "でんしゃ", "じてんしゃ", "ひこうき", "ちかてつ", "えき",
        "くうこう", "としょかん", "びょういん", "がっこう", "きょうしつ", "せんせい", "ともだち", "かぞく",
        "ねこ", "いぬ", "うさぎ", "ぞう", "きりん", "くま", "きつね", "たぬき",
        "きんぎょ", "ちょうちょう", "ひまわり", "さくら", "もみじ", "ゆきだるま", "はなび", "ゆうやけ",
        "にじ", "てんき", "たいふう", "かみなり", "げつようび", "にちようび", "たんじょうび", "おしょうがつ",
        "なつやすみ", "けいたいでんわ", "けんばん", "がめん", "しゃしん", "おんがく", "えいが", "まんが",
        "しょうせつ", "しんぶん", "じしょ", "えんぴつ", "けしごむ", "めがね", "ぼうし", "くつした",
        "かさ", "さいふ", "とけい", "れいぞうこ", "せんたくき", "そうじき", "ぱそこん", "ぷろぐらむ",
        "ありがとう", "おはよう", "こんにちは", "こんばんは", "おやすみ", "よろしく", "いただきます", "ごちそうさま",
        "おつかれさま", "がんばって", "だいじょうぶ", "たのしい", "うれしい", "おいしい", "すばらしい", "ぴったり",
        "ぽかぽか", "きらきら", "らーめん", "こーひー", "げーむ", "こんとろーらー", "きーぼーど", "にゃーん",
        "けーき", "すーぷ", "かれーらいす", "ちーず", "ぼーる", "めーる", "すまーとふぉん",
    ].map { Prompt($0) }

    /// Kana for the random drill: every kana typed straight from a key,
    /// plus those made with ゛ and ゜.
    static let kanaPool: [String] = {
        var pool = (0..<3).flatMap { r in Kana.keypad[r].flatMap { $0.chars.compactMap { $0 } } }
            .filter { !"「」".contains($0) }
        pool += ["わ", "を", "ん"]
        pool += Kana.voiced.values.filter { $0 != "ゔ" }
        pool += Kana.semiVoiced.values
        return pool
    }()

    static func randomKana(length: Int = 3) -> Prompt {
        let s = (0..<length).map { _ in kanaPool.randomElement()! }.joined()
        return Prompt(s)
    }
}
