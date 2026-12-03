import Foundation

/// Mechanical checks on a generated phrase before it is used as a word to
/// type. The model's output is never trusted as is.
enum PhraseFilter {
    enum Rejection: Equatable {
        case length          // reading or display too short or long
        case untypeable      // not hiragana / ー, or not on the keypad
        case repeated        // the same character many times in a row
        case blocked         // an insult or other word not to practise
        case display         // display has symbols, emoji or URLs
        case mismatch        // the kana in display are not in the reading
        case description     // about the task, not a phrase (…のチャット)
    }

    static let readingLength = 2...20
    static let displayLength = 1...20

    /// Words not to show, matched in the reading where a word starts (so
    /// くそ is not found in ミシック装備, みしっく|そうび).
    static let blockedReadings = [
        "しね", "ころす", "ころせ", "きえろ", "くそ", "ざこ", "うざ", "ばか", "あほ",
        "ごみ", "きもい", "ちーと", "ぶっころ",
    ]
    /// Written forms of the same, matched anywhere in the display.
    static let blockedDisplays = [
        "死ね", "殺す", "殺せ", "消えろ", "クソ", "糞", "雑魚", "ザコ", "ゴミ",
        "バカ", "馬鹿", "アホ", "キモい", "チート", "http", "www.", ".com", "@",
    ]
    /// Readings that are blocked only as a whole word (as parts of other
    /// words they are fine).
    static let blockedWholeReadings: Set<String> = ["かす", "へた", "でぶ", "ぶす"]

    /// Words of the request that the model echoes into descriptions of
    /// phrases instead of phrases: お題 Diablo IV での会話, 限定アイテムの話題.
    static let descriptionWords = ["お題", "例文", "用語", "言い回し"]
    /// The same, only at the end (チャットで報告します is a phrase).
    static let descriptionEndings = ["チャット", "話題", "会話"]

    /// Signs allowed in display besides letters and digits.
    private static let displaySigns = Set(" ・ー〜、。？！!?")

    /// nil when the phrase can be used.
    static func check(reading: String, display: String?) -> Rejection? {
        guard readingLength.contains(reading.count) else { return .length }
        guard Prompt.typeable(reading), reading.contains(where: { $0 != "ー" }) else {
            return .untypeable
        }
        if hasRun(reading, of: 4) { return .repeated }
        if isBlocked(reading: reading, display: display) { return .blocked }
        guard let display else { return nil }
        guard displayLength.contains(display.count) else { return .length }
        if blockedDisplays.contains(where: { display.localizedCaseInsensitiveContains($0) }) {
            return .blocked
        }
        guard display.allSatisfy({ $0.isLetter || $0.isNumber || displaySigns.contains($0) }),
              !display.unicodeScalars.contains(where: { $0.properties.isEmojiPresentation }) else {
            return .display
        }
        if hasRun(display, of: 4) { return .repeated }
        if descriptionWords.contains(where: display.contains)
            || descriptionEndings.contains(where: display.hasSuffix) {
            return .description
        }
        return kanaFollowReading(display, reading) ? nil : .mismatch
    }

    /// Blocked readings are looked for where a word of the display starts.
    /// Without a display (the built-in words), anywhere in the reading.
    private static func isBlocked(reading: String, display: String?) -> Bool {
        let words = display.flatMap(Reading.words) ?? [reading]
        if words.contains(where: blockedWholeReadings.contains) || blockedWholeReadings.contains(reading) {
            return true
        }
        let joined = Array(words.joined())
        var starts = Set<Int>()
        if display == nil {
            starts = Set(joined.indices)
        } else {
            var at = 0
            for w in words {
                starts.insert(at)
                at += w.count
            }
        }
        return blockedReadings.contains { word in
            let w = Array(word)
            return starts.contains { i in
                i + w.count <= joined.count && Array(joined[i..<i + w.count]) == w
            }
        }
    }

    /// Whether some character appears `n` or more times in a row.
    private static func hasRun(_ s: String, of n: Int) -> Bool {
        var last: Character?, run = 0
        for c in s {
            run = c == last ? run + 1 : 1
            last = c
            if run >= n { return true }
        }
        return false
    }

    /// The kana in display (katakana read as hiragana) must appear in the
    /// reading in the same order: ミシック出た → みしっく…た fits みしっくでた.
    private static func kanaFollowReading(_ display: String, _ reading: String) -> Bool {
        let hira = Reading.hiragana(display)
        var runs: [String] = [], current = ""
        for c in hira {
            if isKana(c) {
                current.append(c)
            } else if !current.isEmpty {
                runs.append(current)
                current = ""
            }
        }
        if !current.isEmpty { runs.append(current) }
        // A display of kana only must be the reading itself.
        if runs.count == 1 && runs[0].count == hira.filter({ !$0.isWhitespace }).count {
            return runs[0] == reading
        }
        var rest = reading[...]
        for r in runs {
            guard let found = rest.range(of: r) else { return false }
            rest = rest[found.upperBound...]
        }
        return true
    }

    private static func isKana(_ c: Character) -> Bool {
        c == "ー" || ("ぁ"..."ゖ").contains(String(c))
    }
}
