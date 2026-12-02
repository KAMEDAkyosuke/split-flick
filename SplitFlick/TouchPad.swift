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

enum ScreenMetrics {
    /// Pixels per inch of the screen, looked up from its native resolution
    /// (there is no API for it). Most current iPhones are 460 ppi.
    static func ppi(nativeBounds: CGSize) -> CGFloat {
        let dims = [nativeBounds.width, nativeBounds.height].map { Int($0.rounded()) }.sorted()
        switch (dims[0], dims[1]) {
        case (1878, 2670): return 430      // iPhone Duo, inner display
        case (1080, 2340): return 476      // iPhone mini
        case (750, 1334): return 326       // iPhone SE (2nd, 3rd generation)
        default: return 460
        }
    }

    static func pointsPerMM(_ screen: UIScreen) -> CGFloat {
        ppi(nativeBounds: screen.nativeBounds.size) / screen.nativeScale / 25.4
    }
}

/// The two trackpads at their real size, at the left and right edges of the
/// input area. As in split-flick.py, only the middle `leftSpan` of the left
/// pad is spread over the keypad; touches outside it count as the outermost keys.
struct PadLayout {
    static let leftSpan: CGFloat = 0.5
    /// From the left and right edges of the screen to the pads, ignoring the
    /// safe area, in millimetres.
    static let edgeMarginMM: CGFloat = 16.5

    let size: CGSize
    /// From each screen edge to its pad, the same on both sides.
    let margin: CGFloat
    /// Side of a pad in points.
    let side: CGFloat
    /// The real size did not fit and the pads were made smaller.
    let shrunk: Bool

    init(size: CGSize, device: PadDevice, pointsPerMM: CGFloat, margin: CGFloat) {
        self.size = size
        self.margin = margin
        let real = device.padMM * pointsPerMM
        let room = min(size.height - 16, size.width / 2 - margin - 8)
        side = max(0, min(real, room))
        shrunk = real > room + 0.5
    }

    var leftPad: CGRect {
        CGRect(x: margin, y: (size.height - side) / 2, width: side, height: side)
    }

    var rightPad: CGRect {
        CGRect(x: size.width - margin - side, y: (size.height - side) / 2,
               width: side, height: side)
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
    let margin: CGFloat

    func makeUIView(context: Context) -> TouchPadView {
        let v = TouchPadView()
        v.game = game
        v.margin = margin
        return v
    }

    func updateUIView(_ v: TouchPadView, context: Context) {
        v.game = game
        v.margin = margin
    }
}

final class TouchPadView: UIView {
    var game: Game?
    var margin: CGFloat = 16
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
        let ppmm = ScreenMetrics.pointsPerMM(screen)
        if abs(game.pointsPerMM - ppmm) > 0.001 { game.pointsPerMM = ppmm }
    }

    private var layout: PadLayout {
        PadLayout(size: bounds.size, device: game?.device ?? .controller,
                  pointsPerMM: game?.pointsPerMM ?? 6, margin: margin)
    }

    /// Position over the keypad, 0..1 inside it.
    private func keypadPoint(_ t: UITouch) -> CGPoint {
        let r = layout.keypad
        let p = t.location(in: self)
        return CGPoint(x: (p.x - r.minX) / r.width, y: (p.y - r.minY) / r.height)
    }

    /// Position in units of the right pad's side, like the trackpad.
    private func rightPoint(_ t: UITouch) -> CGPoint {
        let side = max(layout.side, 1)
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
