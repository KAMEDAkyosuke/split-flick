import Foundation
import FoundationModels
import os

// The prompts say only what to make. The model writes only the phrases:
// their readings come from Reading (the system tokenizer), and whatever can
// be checked mechanically (length, characters, duplicates, blocked words) is
// left to PhraseFilter and is not asked of the model.

@Generable
struct GeneratedPhrases {
    nonisolated static let size = 6

    @Guide(description: "例文の一覧。漢字やカタカナを使ったふつうの書き方", .count(GeneratedPhrases.size))
    var phrases: [String]
}

/// Makes words to type about a theme with the on-device model.
@MainActor
enum WordGenerator {
    /// Words to make in all.
    static let count = 40
    nonisolated fileprivate static let log = Logger(subsystem: "SplitFlick", category: "WordGenerator")

    /// Why the model cannot be used now, or nil when it can.
    static var unavailableReason: String? {
        switch SystemLanguageModel.default.availability {
        case .available: return nil
        case .unavailable(let reason):
            switch reason {
            case .deviceNotEligible: return "この機種は Apple Intelligence に対応していません"
            case .appleIntelligenceNotEnabled: return "Apple Intelligence がオフになっています"
            case .modelNotReady: return "モデルを準備中です。しばらくしてから試してください"
            @unknown default: return "オンデバイスモデルを使えません"
            }
        }
    }

    /// Requests at most, of GeneratedPhrases.size each: the small model
    /// loops on long lists, so it is asked for a few at a time.
    private static let rounds = 8
    /// A phrase being written longer than this is a loop: stop that request.
    private static let runaway = 24
    /// Tokens per request at most, in case the model loops where `runaway`
    /// does not see it (a request once ran past the 8192-token context).
    private static let maxTokens = 512

    private static let instructions = """
        あなたはひらがなのタイピング練習に使う例文を作ります。\
        お題の用語や、オンラインゲームのチャットでよく使う言い回しを作ってください。
        """

    /// Phrases for the theme Diablo IV, to show what is wanted.
    private static let examples = [
        "ヘルタイド", "ミシック出た", "離席します", "ナイスドロップ", "パラゴン", "ボス行きますか",
        "お疲れさまでした", "ワールドボス",
    ]

    /// A request that has not finished after this long is given up: one
    /// once never finished.
    private static let roundTimeout: Duration = .seconds(20)

    /// Makes the words, all of them before returning: up to `count`, typeable
    /// and without duplicates. `progress` gets how many there are so far.
    static func generate(theme: String, progress: @escaping (Int) -> Void) async throws -> [Prompt] {
        log.info("generating: \(theme, privacy: .public)")
        let found = Found(progress: progress)
        var lastError: Error?
        for round in 1...rounds where found.words.count < count {
            log.info("round \(round) started")
            do {
                let finished = try await withTimeout(roundTimeout) {
                    try await generateRound(theme: theme, into: found)
                }
                log.info("round \(round) \(finished ? "finished" : "timed out", privacy: .public): \(found.words.count) words so far")
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                log.error("round \(round) failed: \(String(reflecting: error), privacy: .public)")
                lastError = error
            }
            try Task.checkCancellation()
        }
        let words = Array(found.words.prefix(count))
        log.info("generated \(words.count) words: \(words.map { $0.reading.joined() }.joined(separator: " "), privacy: .public)")
        if words.isEmpty, let lastError { throw lastError }
        return words
    }

    /// The words made so far, kept across requests (and through a request
    /// that times out).
    @MainActor private final class Found {
        private(set) var words: [Prompt] = []
        private var seen = Set<Prompt>()
        let progress: (Int) -> Void

        init(progress: @escaping (Int) -> Void) { self.progress = progress }

        func add(_ p: Prompt) {
            guard seen.insert(p).inserted else { return }
            words.append(p)
            WordGenerator.log.info("accepted: \(p.display ?? "-", privacy: .public) / \(p.reading.joined(), privacy: .public)")
            progress(words.count)
        }
    }

    private static func generateRound(theme: String, into found: Found) async throws {
        let session = LanguageModelSession(instructions: instructions)
        // Listing the words already made here set off the guardrails, so
        // duplicates are only removed afterwards.
        let shown = examples.shuffled().prefix(3).joined(separator: "、")
        let request = """
            お題: \(theme)
            例文を\(GeneratedPhrases.size)個作ってください。お題の用語と、チャットでよく使う言い回しを混ぜてください。
            例（Diablo IV の場合）: \(shown)
            """
        var phrases: [String] = []
        var taken = 0
        let stream = session.streamResponse(
            to: request, generating: GeneratedPhrases.self,
            options: GenerationOptions(temperature: 0.8, maximumResponseTokens: maxTokens))
        for try await snapshot in stream {
            phrases = snapshot.content.phrases ?? []
            if let last = phrases.last, last.count > runaway {
                log.info("stopped a runaway phrase: \(last, privacy: .public)")
                phrases.removeLast()
                break
            }
            // The last phrase may still be being written.
            while taken < phrases.count - 1 {
                prompts(from: phrases[taken]).forEach(found.add)
                taken += 1
            }
        }
        while taken < phrases.count {
            prompts(from: phrases[taken]).forEach(found.add)
            taken += 1
        }
    }

    /// Runs `operation`, giving up on it after `limit`: true if it finished.
    /// The operation is cancelled on time-out, but not waited for, in case
    /// it does not stop.
    private static func withTimeout(_ limit: Duration,
                                    _ operation: @escaping () async throws -> Void) async throws -> Bool {
        let once = Once()
        var work: Task<Void, Never>?
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (done: CheckedContinuation<Bool, Error>) in
                once.done = done
                work = Task {
                    do {
                        try await operation()
                        once.resume(.success(true))
                    } catch {
                        once.resume(.failure(error))
                    }
                }
                Task {
                    try? await Task.sleep(for: limit)
                    work?.cancel()
                    once.resume(.success(false))
                }
            }
        } onCancel: {
            Task { @MainActor in
                work?.cancel()
                once.resume(.failure(CancellationError()))
            }
        }
    }

    @MainActor private final class Once {
        var done: CheckedContinuation<Bool, Error>?

        func resume(_ result: Result<Bool, Error>) {
            done?.resume(with: result)
            done = nil
        }
    }

    /// The phrases in a piece of text: the model often joins several with
    /// 、 or ！, so it is split there. Each is checked on its own.
    private static func prompts(from text: String) -> [Prompt] {
        text.split(whereSeparator: { punctuation.contains($0) })
            .compactMap { prompt(from: String($0)) }
    }

    private static func prompt(from text: String) -> Prompt? {
        let display = cleanDisplay(text)
        guard !display.isEmpty else { return nil }
        guard let reading = Reading.of(display) else {
            log.info("no reading: \(display, privacy: .public)")
            return nil
        }
        let r = reading.filter { !$0.isWhitespace && !punctuation.contains($0) }
        if let rejection = PhraseFilter.check(reading: r, display: display) {
            log.info("rejected \(String(describing: rejection), privacy: .public): \(display, privacy: .public) / \(r, privacy: .public)")
            return nil
        }
        return Prompt(r, display: display)
    }

    private static let punctuation = Set("、。，．,.！？!?・「」『』")

    /// The display without a reading in brackets and without signs at
    /// either end.
    private static func cleanDisplay(_ text: String) -> String {
        let noReading = text.replacing(#/[（(][^）)]*[）)]/#, with: "")
        return noReading.trimmingCharacters(
            in: .whitespaces.union(CharacterSet(charactersIn: String(punctuation))))
    }
}
