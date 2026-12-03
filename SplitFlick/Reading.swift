import Foundation

/// The reading of Japanese text in hiragana, found mechanically with the
/// system's Japanese tokenizer, so the model never has to write readings.
enum Reading {
    /// nil when some part cannot be read reliably (Latin letters: IV would
    /// be read いゔ). Punctuation and spaces are left out.
    static func of(_ text: String) -> String? {
        words(text)?.joined()
    }

    /// The reading of each word of the text, as the tokenizer splits it.
    static func words(_ text: String) -> [String]? {
        let s = text as CFString
        let tokenizer = CFStringTokenizerCreate(nil, s, CFRangeMake(0, CFStringGetLength(s)),
                                                kCFStringTokenizerUnitWord,
                                                Locale(identifier: "ja") as CFLocale)
        var words: [String] = []
        while CFStringTokenizerAdvanceToNextToken(tokenizer) != [] {
            let r = CFStringTokenizerGetCurrentTokenRange(tokenizer)
            let token = (text as NSString).substring(with: NSRange(location: r.location, length: r.length))
            if token.unicodeScalars.contains(where: { $0.isASCII && $0.properties.isAlphabetic }) {
                return nil
            }
            if isKana(token) {
                // Taken as written: the transcription turns ワールド into わあるど.
                words.append(hiragana(token))
            } else {
                guard let latin = CFStringTokenizerCopyCurrentTokenAttribute(
                        tokenizer, kCFStringTokenizerAttributeLatinTranscription) as? String,
                      let kana = latin.applyingTransform(.latinToHiragana, reverse: false) else {
                    return nil
                }
                words.append(kana)
            }
        }
        return words.isEmpty ? nil : words
    }

    /// Katakana as hiragana, keeping ー (ICU's transform turns ー into the
    /// vowel before it: ワールド → わあるど).
    static func hiragana(_ s: String) -> String {
        String(String.UnicodeScalarView(s.unicodeScalars.map { u in
            (0x30A1...0x30F6).contains(u.value) ? Unicode.Scalar(u.value - 0x60)! : u
        }))
    }

    static func isKana(_ s: String) -> Bool {
        hiragana(s).allSatisfy { $0 == "ー" || ("ぁ"..."ゖ").contains(String($0)) }
    }
}
