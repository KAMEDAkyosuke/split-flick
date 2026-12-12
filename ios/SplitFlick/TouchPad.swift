import SwiftUI
import UIKit

/// The controller whose trackpads are reproduced at their real size.
enum PadDevice: String, CaseIterable, Identifiable {
    case controller = "Steam Controller"
    case deck = "Steam Deck"
    var id: String { rawValue }

    /// Side of the square trackpad, in millimetres.
    var padMM: CGFloat {
        switch self {
        case .controller: return 34.5
        case .deck: return 32.5
        }
    }
}

/// The two trackpads, always at their real size, laid out on the whole
/// screen (ignoring the safe area). As in split-flick.py, only the middle
/// `leftSpan` of the left pad is spread over the keypad; touches outside it
/// count as the outermost keys.
///
/// The pads are placed first, near the bottom of the screen; the rest of the
/// UI gets the room above them.
struct PadLayout: Equatable {
    static let leftSpan: CGFloat = 0.5
    /// From the left and right edges of the screen to the pads, in millimetres.
    static let edgeMarginMM: CGFloat = 16.5
    /// From the bottom edge of the screen to the pads, in millimetres.
    static let bottomMarginMM: CGFloat = 3

    let size: CGSize
    /// Side of a pad in points: the real size, never made smaller.
    let side: CGFloat
    /// From each side edge of the screen to its pad, the same on both sides.
    let margin: CGFloat
    /// Top of both pads.
    let top: CGFloat

    init(size: CGSize, device: PadDevice, pointsPerMM: CGFloat) {
        self.size = size
        side = device.padMM * pointsPerMM
        // Only on a screen too narrow for the margin does it give way.
        margin = max(0, min(PadLayout.edgeMarginMM * pointsPerMM, size.width / 2 - side - 8))
        top = max(0, size.height - PadLayout.bottomMarginMM * pointsPerMM - side)
    }

    var leftPad: CGRect {
        CGRect(x: margin, y: top, width: side, height: side)
    }

    var rightPad: CGRect {
        CGRect(x: size.width - margin - side, y: top, width: side, height: side)
    }

    var keypad: CGRect {
        let inset = side * (1 - PadLayout.leftSpan) / 2
        return leftPad.insetBy(dx: inset, dy: inset)
    }
}

/// Two-thumb touch input: the left half chooses the key (row), the right
/// half flicks. UIKit is used so both thumbs are tracked independently.
struct TouchPad: UIViewRepresentable {
    let game: Game
    let layout: PadLayout

    func makeUIView(context: Context) -> TouchPadView {
        let v = TouchPadView()
        v.game = game
        v.layout = layout
        return v
    }

    func updateUIView(_ v: TouchPadView, context: Context) {
        v.game = game
        v.layout = layout
    }
}

final class TouchPadView: UIView {
    var game: Game?
    /// Where the pads are drawn, in this view's coordinates (the whole screen).
    var layout: PadLayout?
    private var left: UITouch?
    private var right: UITouch?

    override init(frame: CGRect) {
        super.init(frame: frame)
        isMultipleTouchEnabled = true
        backgroundColor = .clear
    }

    required init?(coder: NSCoder) { fatalError() }

    // The screen changes when the iPhone Duo is folded or unfolded.
    override func layoutSubviews() {
        super.layoutSubviews()
        updateScreen()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        updateScreen()
    }

    private func updateScreen() {
        guard let game, let screen = window?.windowScene?.screen else { return }
        let density = ScreenMetrics.density(of: screen)
        let ppmm = ScreenMetrics.pointsPerMM(density, screen: screen)
        if abs(game.pointsPerMM - ppmm) > 0.001 { game.pointsPerMM = ppmm }
    }

    /// Position over the keypad, 0..1 inside it.
    private func keypadPoint(_ t: UITouch) -> CGPoint {
        guard let r = layout?.keypad, r.width > 0 else { return .zero }
        let p = t.location(in: self)
        return CGPoint(x: (p.x - r.minX) / r.width, y: (p.y - r.minY) / r.height)
    }

    /// Position in units of the right pad's side, like the trackpad.
    private func rightPoint(_ t: UITouch) -> CGPoint {
        let side = max(layout?.side ?? 1, 1)
        let p = t.location(in: self)
        return CGPoint(x: p.x / side, y: p.y / side)
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        for t in touches {
            if t.location(in: self).x < bounds.midX {
                left = t                     // the newest thumb on the left wins
                game?.leftMoved(to: keypadPoint(t))
            } else if right == nil {
                right = t
                game?.rightBegan(rightPoint(t))
            }
        }
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        for t in touches {
            if t === left { game?.leftMoved(to: keypadPoint(t)) }
            if t === right { game?.rightMoved(rightPoint(t)) }
        }
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        for t in touches {
            if t === left {
                left = nil
                game?.leftMoved(to: nil)
            }
            if t === right {
                right = nil
                game?.rightMoved(rightPoint(t))
                game?.rightEnded()
            }
        }
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        touchesEnded(touches, with: event)
    }
}
