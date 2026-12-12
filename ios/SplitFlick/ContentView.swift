import SwiftUI

private enum Palette {
    static let background = Color(red: 0.08, green: 0.09, blue: 0.11)
    static let key = Color.white.opacity(0.10)
    static let accent = Color(red: 0.35, green: 0.55, blue: 1)
    static let hint = Color(red: 1, green: 0.85, blue: 0.3)
    static let done = Color(red: 0.45, green: 0.85, blue: 0.55)
    static let miss = Color(red: 1, green: 0.4, blue: 0.35)
}

struct ContentView: View {
    /// From the top of the screen (its safe area) to the top panel.
    static let panelTopMargin: CGFloat = 16

    /// Height of the top panel: the title screen's settings, or the word
    /// being typed.
    static func panelHeight(_ phase: Game.Phase) -> CGFloat {
        switch phase {
        case .title, .result: return 136
        case .countdown, .playing: return 120
        }
    }

    @State private var game = Game()

    var body: some View {
        GeometryReader { geo in
            let insets = geo.safeAreaInsets
            // The pads come first: at their real size on the whole screen,
            // ignoring the safe area, behind everything else.
            let layout = PadLayout(
                size: CGSize(width: geo.size.width + insets.leading + insets.trailing,
                             height: geo.size.height + insets.top + insets.bottom),
                device: game.device, pointsPerMM: game.pointsPerMM)
            // The top panel is fixed to the top of the screen and the pads to
            // its bottom and sides, so switching pad sizes moves only the pads.
            // On a screen too low for both, the pads go translucent under it.
            let panelHeight = ContentView.panelHeight(game.phase)
            let panelBottom = insets.top + ContentView.panelTopMargin + panelHeight
            VStack(spacing: 0) {
                // The countdown and the word being typed are centred on the
                // whole screen, like the pads, ignoring the safe area.
                let fullWidth = game.phase == .countdown || game.phase == .playing
                TopPanel(game: game, margin: layout.margin)
                    .frame(height: panelHeight)
                    .padding(.top, ContentView.panelTopMargin)
                    .padding(.horizontal, fullWidth ? 0 : 8)
                    .ignoresSafeArea(edges: fullWidth ? .horizontal : [])
                Spacer(minLength: 0)
            }
            .background {
                PadsLayer(game: game, layout: layout, translucent: panelBottom > layout.top + 0.5)
                    .ignoresSafeArea()
            }
        }
        .background(Palette.background.ignoresSafeArea())
    }
}

// MARK: - top panel

private struct TopPanel: View {
    let game: Game
    /// From each screen edge to its pad (used while playing).
    let margin: CGFloat

    var body: some View {
        switch game.phase {
        case .title: TitleView(game: game)
        case .countdown:
            Text("\(game.countdown)")
                .font(.system(size: 80, weight: .bold, design: .rounded))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .allowsHitTesting(false)
        case .playing: PlayView(game: game, margin: margin)
        case .result: ResultView(game: game)
        }
    }
}

private struct TitleView: View {
    @Bindable var game: Game

    private var description: String {
        switch game.mode {
        case .kana:
            return "左手で行を選び、右手でフリック（タップ あ・← い・↑ う・→ え・↓ お）。濁点や小文字は ゛゜ キーで後から付けます。"
        case .alpha:
            return "左手で abc などのキーを選び、右手でフリック（タップ・←・↑・→ の順）。大文字は小文字を打ってから a/A キーで。"
        case .symbol:
            return "左手で 1〜0 などのキーを選び、右手でフリック（タップは数字、← ↑ → ↓ で記号）。"
        }
    }

    var body: some View {
        HStack(alignment: .center, spacing: 24) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .firstTextBaseline) {
                    Text("スプリットフリック練習")
                        .font(.title2.bold())
                    Text("ベスト \(game.best) 文字 / 60秒")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if let message = game.aiMessage {
                    Text(message)
                        .font(.caption)
                        .foregroundStyle(Palette.miss)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    Text(description)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .allowsHitTesting(false)

            VStack(spacing: 12) {
                Picker("パッド", selection: $game.device) {
                    ForEach(PadDevice.allCases) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented)
                HStack(spacing: 16) {
                    Picker("文字", selection: $game.mode) {
                        ForEach(InputMode.allCases) { Text($0.rawValue).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    Toggle("ガイド", isOn: $game.guide)
                        .fixedSize()
                }
                HStack {
                    if game.mode == .kana {
                        Toggle("AI 例文", isOn: $game.aiWords)
                            .fixedSize()
                    }
                    if game.usesAI {
                        TextField("お題", text: $game.theme)
                            .textFieldStyle(.roundedBorder)
                            .submitLabel(.done)
                    } else {
                        Spacer()
                    }
                    if game.preparing {
                        Button { game.quit() } label: {
                            HStack(spacing: 6) {
                                ProgressView()
                                Text("生成中 \(game.preparedCount)/\(WordGenerator.count)")
                                    .monospacedDigit()
                            }
                        }
                        .buttonStyle(.bordered)
                    } else {
                        Button("スタート") { game.start() }
                            .buttonStyle(.borderedProminent)
                    }
                }
            }
            .frame(width: 320)
        }
        .padding(.horizontal, 16)
        .frame(maxHeight: .infinity)
    }
}

private struct PlayView: View {
    let game: Game
    let margin: CGFloat

    var body: some View {
        VStack(spacing: 6) {
            HStack {
                Button { game.quit() } label: {
                    Image(systemName: "xmark.circle.fill").font(.title2)
                }
                .tint(.secondary)
                Group {
                    ProgressView(value: game.timeLeft, total: Game.duration)
                        .tint(game.timeLeft < 10 ? Palette.miss : Palette.accent)
                    Text(String(format: "%2.0f秒", game.timeLeft.rounded(.up)))
                        .font(.callout.monospacedDigit())
                        .frame(width: 44)
                    Text("\(game.correct) 文字・\(game.kpm) 打/分・ミス \(game.misses)")
                        .font(.callout.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                .allowsHitTesting(false)
            }
            .padding(.horizontal, margin)       // lined up with the pads
            Spacer(minLength: 0)
            Group {
                ReadingView(judge: game.judge, missFlash: game.missFlash)
                HStack(spacing: 16) {
                    if let display = game.prompt.display {
                        Text(display)
                    }
                    Text("次: \(game.nextPrompt.reading.joined())")
                        .foregroundStyle(.secondary)
                }
                .font(.caption)
            }
            .allowsHitTesting(false)
            Spacer(minLength: 0)
        }
        .padding(.top, 8)
    }
}

private struct ReadingView: View {
    let judge: Judge
    let missFlash: Int
    @State private var shake: CGFloat = 0

    /// Words up to 14 characters are shown at 40 pt; longer ones (up to 20)
    /// are made smaller so they stay on one line.
    private var fontSize: CGFloat {
        40 * min(1, 14 / CGFloat(max(judge.reading.count, 1)))
    }

    var body: some View {
        HStack(spacing: 2) {
            ForEach(Array(judge.reading.enumerated()), id: \.offset) { i, ch in
                let current = i == judge.pos
                Text(current ? (judge.pending ?? ch) : ch)
                    .font(.system(size: fontSize, weight: .bold))
                    .foregroundStyle(i < judge.pos ? Palette.done
                                     : current && judge.pending != nil ? Palette.hint
                                     : current ? .white : .white.opacity(0.45))
                    .padding(.horizontal, 2)
                    .overlay(alignment: .bottom) {
                        if current {
                            Rectangle().fill(Palette.accent).frame(height: 3)
                        }
                    }
            }
        }
        .offset(x: shake)
        .onChange(of: missFlash) {
            withAnimation(.linear(duration: 0.04).repeatCount(4, autoreverses: true)) { shake = 6 }
            withAnimation(.linear(duration: 0.04).delay(0.16)) { shake = 0 }
        }
    }
}

private struct ResultView: View {
    let game: Game

    var body: some View {
        HStack(spacing: 28) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline) {
                    Text("\(game.correct)")
                        .font(.system(size: 44, weight: .bold, design: .rounded))
                    Text("文字")
                    if game.newBest {
                        Text("ベスト更新！")
                            .font(.callout.bold())
                            .foregroundStyle(Palette.hint)
                    }
                }
                Text("\(game.kpm) 打/分・正確さ \(Int((game.accuracy * 100).rounded()))%・\(game.wordsDone) 問・ミス \(game.misses)")
                    .font(.callout.monospacedDigit())
                    .foregroundStyle(.secondary)
                if !game.weakKeys.isEmpty {
                    Text("苦手: " + game.weakKeys.map { "\($0.0)×\($0.1)" }.joined(separator: "  "))
                        .font(.callout)
                        .foregroundStyle(Palette.miss)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .allowsHitTesting(false)
            VStack(spacing: 10) {
                Button("もう一度") { game.start() }
                    .buttonStyle(.borderedProminent)
                Button("タイトルへ") { game.quit() }
                    .buttonStyle(.bordered)
            }
        }
        .padding(.horizontal, 16)
        .frame(maxHeight: .infinity)
    }
}

// MARK: - input area

/// The pads and their touch input, on the whole screen, under the top panel.
/// Touches on the top panel's controls go to them; anywhere else (also over
/// its text) they reach the pads.
private struct PadsLayer: View {
    let game: Game
    let layout: PadLayout
    let translucent: Bool

    var body: some View {
        ZStack(alignment: .topLeading) {
            Group {
                PadSurface(side: layout.side)
                    .position(x: layout.leftPad.midX, y: layout.leftPad.midY)
                KeypadView(game: game, keypad: layout.keypad.size, pad: layout.side)
                    .position(x: layout.keypad.midX, y: layout.keypad.midY)
                PadSurface(side: layout.side)
                    .position(x: layout.rightPad.midX, y: layout.rightPad.midY)
                FlickCross(game: game, cell: layout.side / 3)
                    .position(x: layout.rightPad.midX, y: layout.rightPad.midY)
            }
            .opacity(translucent ? 0.45 : 1)
            .allowsHitTesting(false)
            if game.phase == .title {
                // What is typed on the title screen, above the pads and as
                // wide as both together (the gap between them can be only
                // about 10 mm, e.g. on iPhone Duo's outer display).
                let span = layout.rightPad.maxX - layout.leftPad.minX
                // Its bottom 16 pt above the pads' top.
                TrialText(text: game.lastTyped)
                    .frame(width: max(span, 0), height: TrialText.height)
                    .position(x: layout.size.width / 2, y: layout.top - 16 - TrialText.height / 2)
                    .allowsHitTesting(false)
            }
            TouchPad(game: game, layout: layout)
        }
        .frame(width: layout.size.width, height: layout.size.height)
    }
}

/// The text typed for trying the keypad, ending in a blinking caret.
private struct TrialText: View {
    static let height: CGFloat = 26
    let text: String

    var body: some View {
        HStack(spacing: 1) {
            Text(text)
                .lineLimit(1)
                .truncationMode(.head)
            TimelineView(.periodic(from: .now, by: 0.5)) { context in
                let on = Int(context.date.timeIntervalSinceReferenceDate * 2) % 2 == 0
                Rectangle()
                    .fill(Palette.accent)
                    .frame(width: 2, height: TrialText.height)
                    .opacity(on ? 1 : 0)
            }
            .fixedSize()
        }
        .font(.title3.monospaced())
    }
}

/// The trackpad itself, at its real size.
private struct PadSurface: View {
    let side: CGFloat

    var body: some View {
        RoundedRectangle(cornerRadius: side * 0.08)
            .fill(Color.white.opacity(0.04))
            .strokeBorder(Color.white.opacity(0.18), lineWidth: 1)
            .frame(width: side, height: side)
    }
}

private struct KeyCap: View {
    let text: String
    let width: CGFloat
    let height: CGFloat
    let fill: Color
    var outline: Color? = nil

    var body: some View {
        let s = min(width, height)
        RoundedRectangle(cornerRadius: s * 0.14)
            .fill(fill)
            .overlay {
                if let outline {
                    RoundedRectangle(cornerRadius: s * 0.14).strokeBorder(outline, lineWidth: 2)
                }
            }
            .overlay {
                Text(text)
                    .font(.system(size: s * (text.count <= 1 ? 0.62 : 0.42), weight: .medium))
                    .minimumScaleFactor(0.5)
                    .lineLimit(1)
                    .foregroundStyle(.white)
            }
            .padding(s * 0.05)
            .frame(width: width, height: height)
    }
}

/// The keypad over the middle of the left pad (cells are not square: the
/// pad's square middle is split into 3 columns and 4 rows).
private struct KeypadView: View {
    let game: Game
    let keypad: CGSize
    let pad: CGFloat

    var body: some View {
        let hint = game.hint
        let w = keypad.width / CGFloat(Kana.cols), h = keypad.height / CGFloat(Kana.rows)
        VStack(spacing: 0) {
            ForEach(0..<Kana.rows, id: \.self) { r in
                HStack(spacing: 0) {
                    ForEach(0..<Kana.cols, id: \.self) { c in
                        let pos = KeyPos(row: r, col: c)
                        KeyCap(text: game.mode.key(pos).label, width: w, height: h,
                               fill: pos == game.key ? Palette.accent : Palette.key,
                               outline: hint?.0 == pos ? Palette.hint : nil)
                    }
                }
            }
        }
        .frame(width: keypad.width, height: keypad.height)
        .overlay(alignment: .topLeading) {
            if let t = game.leftTouch {
                // Where the thumb is on the pad, which may be outside the keypad.
                let reach = (pad - keypad.width) / 2
                Circle()
                    .fill(Palette.hint)
                    .frame(width: 8, height: 8)
                    .offset(x: min(max(t.x * keypad.width, -reach), keypad.width + reach) - 4,
                            y: min(max(t.y * keypad.height, -reach), keypad.height + reach) - 4)
                    .allowsHitTesting(false)
            }
        }
    }
}

/// Phone-style cross over the right pad: centre あ, ← い ↑ う → え ↓ お.
private struct FlickCross: View {
    let game: Game
    let cell: CGFloat

    private static let spots: [(Flick, CGFloat, CGFloat)] = [
        (.tap, 0, 0), (.west, -1, 0), (.north, 0, -1), (.east, 1, 0), (.south, 0, 1),
    ]

    var body: some View {
        let chars = game.rowChars
        let active = game.currentFlick
        let hint = game.hint.flatMap { $0.0 == game.key ? $0.1 : nil }
        ZStack {
            ForEach(Self.spots, id: \.0) { f, dx, dy in
                KeyCap(text: chars[f.rawValue] ?? "", width: cell, height: cell,
                       fill: f == active ? Palette.accent : Palette.key,
                       outline: f == hint ? Palette.hint : nil)
                    .offset(x: dx * cell, y: dy * cell)
            }
        }
        .frame(width: cell * 3, height: cell * 3)
    }
}
