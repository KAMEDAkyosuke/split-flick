import Foundation
import Observation
import UIKit

/// Judges typed kana against a prompt. A character typed without its ゛ ゜ or
/// 小 (か for が) is held as `pending` until the modifier makes it right.
struct Judge {
    enum Result: Equatable {
        case advanced       // the expected character is done
        case pending        // on the way to it (needs ゛ ゜ 小)
        case miss
    }

    var reading: [String]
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
            let modifiers = Kana.key(Kana.modifierKey).chars
            for (i, how) in modifiers.enumerated() {
                if let how, Kana.actions.contains(how), Kana.modify(p, how) == exp {
                    return (Kana.modifierKey, Flick(rawValue: i)!)
                }
            }
            return nil
        }
        return Kana.locate(exp) ?? Kana.locate(Kana.base(exp))
    }
}

enum GameMode: String, CaseIterable, Identifiable {
    case words = "単語"
    case kana = "ランダムかな"
    var id: String { rawValue }

    func nextPrompt(after last: Prompt?) -> Prompt {
        switch self {
        case .words:
            var p = Words.all.randomElement()!
            while p == last { p = Words.all.randomElement()! }
            return p
        case .kana:
            return Words.randomKana()
        }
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
    var mode = GameMode.words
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
    private let selection = UISelectionFeedbackGenerator()
    private let tapFeedback = UIImpactFeedbackGenerator(style: .light)
    private let missFeedback = UIImpactFeedbackGenerator(style: .rigid)

    init() {
        guide = UserDefaults.standard.object(forKey: "guide") as? Bool ?? true
        device = UserDefaults.standard.string(forKey: "device").flatMap(PadDevice.init) ?? .controller
    }

    func best(_ mode: GameMode) -> Int {
        UserDefaults.standard.integer(forKey: "best.\(mode.rawValue)")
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

    func start() {
        loop?.cancel()
        correct = 0
        misses = 0
        wordsDone = 0
        missCounts = [:]
        newBest = false
        timeLeft = Game.duration
        prompt = mode.nextPrompt(after: nil)
        nextPrompt = mode.nextPrompt(after: prompt)
        judge = Judge(reading: prompt.reading)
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
        phase = .title
    }

    private func finish() {
        phase = .result
        if correct > best(mode) {
            UserDefaults.standard.set(correct, forKey: "best.\(mode.rawValue)")
            newBest = true
        }
    }

    // MARK: input

    var rowChars: [String?] { Kana.key(key).chars }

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
                nextPrompt = mode.nextPrompt(after: prompt)
                judge = Judge(reading: prompt.reading)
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
