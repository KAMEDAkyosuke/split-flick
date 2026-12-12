import Foundation
import Observation
import UIKit

/// Judges typed characters against a prompt. A character typed without its
/// ゛ ゜ 小 or upper case (か for が, a for A) is held as `pending` until the
/// modifier makes it right.
struct Judge {
    enum Result: Equatable {
        case advanced       // the expected character is done
        case pending        // on the way to it (needs ゛ ゜ 小)
        case miss
    }

    var reading: [String]
    /// The keypad the hint points at.
    var mode = InputMode.kana
    var pos = 0
    var pending: String?

    var expected: String? { pos < reading.count ? reading[pos] : nil }
    var finished: Bool { pos >= reading.count }

    mutating func input(_ entry: String) -> Result {
        guard let exp = expected else { return .miss }
        if Kana.actions.contains(entry) {
            guard let p = pending else { return .miss }
            let n = Kana.modify(p, entry)
            if n == p { return .miss }
            return settle(n, exp)
        }
        if entry == exp { return settle(entry, exp) }
        if Kana.base(entry) == Kana.base(exp) && Kana.base(exp) != exp {
            pending = entry
            return .pending
        }
        return .miss
    }

    private mutating func settle(_ ch: String, _ exp: String) -> Result {
        if ch == exp {
            pos += 1
            pending = nil
            return .advanced
        }
        pending = ch
        return .pending
    }

    /// Where the next thing to type is: a key and its flick direction.
    var hint: (KeyPos, Flick)? {
        guard let exp = expected else { return nil }
        if let p = pending {
            let modifiers = mode.key(Kana.modifierKey).chars
            for (i, how) in modifiers.enumerated() {
                if let how, Kana.actions.contains(how), Kana.modify(p, how) == exp {
                    return (Kana.modifierKey, Flick(rawValue: i)!)
                }
            }
            return nil
        }
        return Kana.locate(exp, in: mode) ?? Kana.locate(Kana.base(exp), in: mode)
    }
}

@MainActor
@Observable
final class Game {
    enum Phase { case title, countdown, playing, result }

    static let duration: TimeInterval = 60
    /// A right-hand slide shorter than this (fraction of the pad's side)
    /// counts as a tap, as FLICK_MIN in split-flick.py.
    static let flickMin: CGFloat = 0.12
    /// Keep the current key until the thumb is this far (fraction of a key)
    /// past its edge, so a thumb on a border does not flicker between keys.
    static let hysteresis: CGFloat = 0.15

    // game
    var phase = Phase.title
    var countdown = 3
    var timeLeft = Game.duration
    var prompt = Prompt("")
    var nextPrompt = Prompt("")
    var judge = Judge(reading: [])
    var correct = 0
    var misses = 0
    var wordsDone = 0
    var missCounts: [String: Int] = [:]
    var missFlash = 0
    var newBest = false
    var guide: Bool {
        didSet { UserDefaults.standard.set(guide, forKey: "guide") }
    }
    var device: PadDevice {
        didSet { UserDefaults.standard.set(device.rawValue, forKey: "device") }
    }
    /// Make the words with the on-device model, about `theme`.
    var aiWords: Bool {
        didSet { UserDefaults.standard.set(aiWords, forKey: "aiWords") }
    }
    var theme: String {
        didSet { UserDefaults.standard.set(theme, forKey: "theme") }
    }
    /// The keypad, and the words practised with it.
    var mode: InputMode {
        didSet {
            UserDefaults.standard.set(mode.rawValue, forKey: "mode")
            lastTyped = ""
        }
    }
    /// The generated words are only for kana.
    var usesAI: Bool { aiWords && mode == .kana }
    /// Making the words before the countdown, and how many are made.
    var preparing = false
    var preparedCount = 0
    /// Why the generated words are not used, shown on the title screen.
    var aiMessage: String?
    /// Points per millimetre on the current screen (set by the touch view).
    var pointsPerMM: CGFloat = 460 / 3 / 25.4

    // input
    var key = KeyPos(row: 0, col: 0)
    var leftTouch: CGPoint?            // normalised 0..1 over the keypad
    var flickStart: CGPoint?           // in units of the right pad's side
    var flickNow: CGPoint?
    var lastTyped = ""                 // shown outside of play

    private var startDate = Date()
    private var loop: Task<Void, Never>?
    private var generation: Task<Void, Never>?
    /// The words of this game, and those already given.
    private var pool = Words.all
    private var used = Set<Prompt>()
    private let selection = UISelectionFeedbackGenerator()
    private let tapFeedback = UIImpactFeedbackGenerator(style: .light)
    private let missFeedback = UIImpactFeedbackGenerator(style: .rigid)

    init() {
        guide = UserDefaults.standard.object(forKey: "guide") as? Bool ?? true
        device = UserDefaults.standard.string(forKey: "device").flatMap(PadDevice.init) ?? .controller
        aiWords = UserDefaults.standard.bool(forKey: "aiWords")
        theme = UserDefaults.standard.string(forKey: "theme") ?? "Diablo IV"
        mode = UserDefaults.standard.string(forKey: "mode").flatMap(InputMode.init) ?? .kana
    }

    /// The best score of each mode. The kana key is from when there was
    /// also a random kana mode.
    private var bestKey: String {
        mode == .kana ? "best.単語" : "best.\(mode.rawValue)"
    }

    var best: Int {
        UserDefaults.standard.integer(forKey: bestKey)
    }

    /// A word at random from the pool, one not given yet if there is one,
    /// and never the same as the last one.
    private func randomWord(after last: Prompt?) -> Prompt {
        let fresh = pool.filter { !used.contains($0) && $0 != last }
        let others = fresh.isEmpty ? pool.filter { $0 != last } : fresh
        let p = others.randomElement() ?? pool.first ?? Prompt("あ")
        used.insert(p)
        return p
    }

    var kpm: Int {
        let elapsed = phase == .result ? Game.duration : Game.duration - timeLeft
        return elapsed > 1 ? Int(Double(correct) / elapsed * 60) : 0
    }

    var accuracy: Double {
        correct + misses == 0 ? 1 : Double(correct) / Double(correct + misses)
    }

    var weakKeys: [(String, Int)] {
        missCounts.sorted { $0.value != $1.value ? $0.value > $1.value : $0.key < $1.key }
            .prefix(5).map { ($0.key, $0.value) }
    }

    var hint: (KeyPos, Flick)? {
        guide && phase == .playing ? judge.hint : nil
    }

    // MARK: flow

    /// Start a game, first making the words when `aiWords` is on: the
    /// countdown starts when all of them are made.
    func start() {
        loop?.cancel()
        generation?.cancel()
        aiMessage = nil
        guard usesAI else {
            pool = Words.of(mode)
            begin()
            return
        }
        if let reason = WordGenerator.unavailableReason {
            aiMessage = reason + "。定番の単語を使います"
            pool = Words.all
            begin()
            return
        }
        let theme = theme.trimmingCharacters(in: .whitespaces)
        preparing = true
        preparedCount = 0
        generation = Task { [weak self] in
            var words: [Prompt] = []
            do {
                words = try await WordGenerator.generate(theme: theme.isEmpty ? "Diablo IV" : theme) { n in
                    self?.preparedCount = n
                }
            } catch {
                guard !Task.isCancelled else { return }
                self?.aiMessage = "例文を作れませんでした（\(error.localizedDescription)）"
            }
            guard let self, !Task.isCancelled, self.preparing else { return }
            if words.count < Game.minimumWords {
                words += Words.all
                self.aiMessage = self.aiMessage ?? "例文が足りないので定番の単語も使います"
            }
            self.pool = words
            self.preparing = false
            self.begin()
        }
    }

    /// With fewer generated words than this, the built-in ones are added.
    static let minimumWords = 3

    private func begin() {
        used = []
        correct = 0
        misses = 0
        wordsDone = 0
        missCounts = [:]
        newBest = false
        timeLeft = Game.duration
        prompt = randomWord(after: nil)
        nextPrompt = randomWord(after: prompt)
        judge = Judge(reading: prompt.reading, mode: mode)
        countdown = 3
        phase = .countdown
        loop = Task { [weak self] in
            for n in [2, 1] {
                try? await Task.sleep(for: .seconds(1))
                guard let self, !Task.isCancelled else { return }
                self.countdown = n
            }
            try? await Task.sleep(for: .seconds(1))
            guard let self, !Task.isCancelled else { return }
            self.phase = .playing
            self.startDate = Date()
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(50))
                self.timeLeft = max(0, Game.duration - Date().timeIntervalSince(self.startDate))
                if self.timeLeft == 0 {
                    self.finish()
                    return
                }
            }
        }
    }

    func quit() {
        loop?.cancel()
        generation?.cancel()
        preparing = false
        phase = .title
    }

    private func finish() {
        generation?.cancel()
        phase = .result
        if correct > best {
            UserDefaults.standard.set(correct, forKey: bestKey)
            newBest = true
        }
    }

    // MARK: input

    var rowChars: [String?] { mode.key(key).chars }

    /// Left thumb on the keypad (nil when lifted; the key stays chosen).
    func leftMoved(to p: CGPoint?) {
        leftTouch = p
        guard let p else { return }
        let new = padKey(p)
        if new != key {
            key = new
            selection.selectionChanged()
        }
    }

    private func padKey(_ p: CGPoint) -> KeyPos {
        let rows = CGFloat(Kana.rows), cols = CGFloat(Kana.cols), m = Game.hysteresis
        let c = CGFloat(key.col), r = CGFloat(key.row)
        if (c - m) / cols <= p.x && p.x < (c + 1 + m) / cols &&
            (r - m) / rows <= p.y && p.y < (r + 1 + m) / rows {
            return key
        }
        let x = min(max(p.x, 0), 0.999), y = min(max(p.y, 0), 0.999)
        return KeyPos(row: Int(y * rows), col: Int(x * cols))
    }

    func rightBegan(_ p: CGPoint) {
        flickStart = p
        flickNow = p
        tapFeedback.prepare()
    }

    func rightMoved(_ p: CGPoint) {
        flickNow = p
    }

    func rightEnded() {
        guard flickStart != nil else { return }
        let f = currentFlick ?? .tap
        flickStart = nil
        flickNow = nil
        if let entry = rowChars[f.rawValue] { enter(entry) }
    }

    /// The direction of the flick in progress.
    var currentFlick: Flick? {
        guard let s = flickStart, let n = flickNow else { return nil }
        let dx = n.x - s.x, dy = n.y - s.y
        if hypot(dx, dy) < Game.flickMin { return .tap }
        if abs(dx) > abs(dy) { return dx < 0 ? .west : .east }
        return dy < 0 ? .north : .south
    }

    private func enter(_ entry: String) {
        guard phase == .playing else {
            if Kana.actions.contains(entry) {
                if let last = lastTyped.last.map(String.init) {
                    lastTyped = String(lastTyped.dropLast()) + Kana.modify(last, entry)
                }
            } else {
                lastTyped = String((lastTyped + entry).suffix(12))
            }
            tapFeedback.impactOccurred()
            return
        }
        let expected = judge.expected
        switch judge.input(entry) {
        case .advanced:
            correct += 1
            tapFeedback.impactOccurred()
            if judge.finished {
                wordsDone += 1
                prompt = nextPrompt
                nextPrompt = randomWord(after: prompt)
                judge = Judge(reading: prompt.reading, mode: mode)
            }
        case .pending:
            tapFeedback.impactOccurred(intensity: 0.6)
        case .miss:
            misses += 1
            if let expected { missCounts[expected, default: 0] += 1 }
            missFlash += 1
            missFeedback.impactOccurred()
        }
    }
}
