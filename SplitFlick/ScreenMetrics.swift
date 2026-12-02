import UIKit

/// Finds the pixel density of the screen, which iOS does not report, so the
/// trackpads can be drawn at their real size.
///
/// 1. The model identifier (e.g. "iPhone19,4") gives the model's displays.
///    A model with two displays (iPhone Duo) is matched by resolution.
/// 2. An unknown identifier falls back to the resolution alone.
/// 3. Otherwise 460 ppi, the density of most current iPhones, is assumed.
enum ScreenMetrics {
    struct Display {
        let short: Int
        let long: Int
        let ppi: CGFloat
        var note: String? = nil
    }

    struct Model {
        let name: String
        let displays: [Display]
    }

    struct Density: Equatable {
        let ppi: CGFloat
        /// What the density was taken from.
        let source: String
        /// The density was assumed, not found.
        let assumed: Bool
    }

    static let fallbackPPI: CGFloat = 460

    private static func d(_ short: Int, _ long: Int, _ ppi: CGFloat, _ note: String? = nil) -> Display {
        Display(short: short, long: long, ppi: ppi, note: note)
    }

    // The iPhones that run iOS 27, from Apple's technical specifications.
    static let models: [String: Model] = {
        let list: [([String], String, [Display])] = [
            (["iPhone12,1"], "iPhone 11", [d(828, 1792, 326)]),
            (["iPhone12,3"], "iPhone 11 Pro", [d(1125, 2436, 458)]),
            (["iPhone12,5"], "iPhone 11 Pro Max", [d(1242, 2688, 458)]),
            (["iPhone12,8"], "iPhone SE（第2世代）", [d(750, 1334, 326)]),
            (["iPhone13,1"], "iPhone 12 mini", [d(1080, 2340, 476)]),
            (["iPhone13,2"], "iPhone 12", [d(1170, 2532, 460)]),
            (["iPhone13,3"], "iPhone 12 Pro", [d(1170, 2532, 460)]),
            (["iPhone13,4"], "iPhone 12 Pro Max", [d(1284, 2778, 458)]),
            (["iPhone14,4"], "iPhone 13 mini", [d(1080, 2340, 476)]),
            (["iPhone14,5"], "iPhone 13", [d(1170, 2532, 460)]),
            (["iPhone14,2"], "iPhone 13 Pro", [d(1170, 2532, 460)]),
            (["iPhone14,3"], "iPhone 13 Pro Max", [d(1284, 2778, 458)]),
            (["iPhone14,6"], "iPhone SE（第3世代）", [d(750, 1334, 326)]),
            (["iPhone14,7"], "iPhone 14", [d(1170, 2532, 460)]),
            (["iPhone14,8"], "iPhone 14 Plus", [d(1284, 2778, 458)]),
            (["iPhone15,2"], "iPhone 14 Pro", [d(1179, 2556, 460)]),
            (["iPhone15,3"], "iPhone 14 Pro Max", [d(1290, 2796, 460)]),
            (["iPhone15,4"], "iPhone 15", [d(1179, 2556, 460)]),
            (["iPhone15,5"], "iPhone 15 Plus", [d(1290, 2796, 460)]),
            (["iPhone16,1"], "iPhone 15 Pro", [d(1179, 2556, 460)]),
            (["iPhone16,2"], "iPhone 15 Pro Max", [d(1290, 2796, 460)]),
            (["iPhone17,3"], "iPhone 16", [d(1179, 2556, 460)]),
            (["iPhone17,4"], "iPhone 16 Plus", [d(1290, 2796, 460)]),
            (["iPhone17,1"], "iPhone 16 Pro", [d(1206, 2622, 460)]),
            (["iPhone17,2"], "iPhone 16 Pro Max", [d(1320, 2868, 460)]),
            (["iPhone17,5"], "iPhone 16e", [d(1170, 2532, 460)]),
            (["iPhone18,3"], "iPhone 17", [d(1206, 2622, 460)]),
            (["iPhone18,4"], "iPhone Air", [d(1260, 2736, 460)]),
            (["iPhone18,1"], "iPhone 17 Pro", [d(1206, 2622, 460)]),
            (["iPhone18,2"], "iPhone 17 Pro Max", [d(1320, 2868, 460)]),
            (["iPhone18,5"], "iPhone 17e", [d(1170, 2532, 460)]),
            (["iPhone19,2"], "iPhone 18 Pro", [d(1206, 2622, 460)]),
            (["iPhone19,3", "iPhone19,7"], "iPhone 18 Pro Max", [d(1320, 2868, 460)]),
            // The inner display is 1878 x 2670 at 430 ppi in Apple's specs,
            // but the simulator reports 2007 x 2853; over the same 7.58-inch
            // diagonal that is 460 ppi, so both are listed.
            (["iPhone19,4"], "iPhone Duo", [d(1878, 2670, 430, "内側画面"), d(2007, 2853, 460, "内側画面"),
                                            d(1398, 2034, 460, "外側画面")]),
        ]
        var t: [String: Model] = [:]
        for (ids, name, displays) in list {
            for id in ids { t[id] = Model(name: name, displays: displays) }
        }
        return t
    }()

    /// The device's model identifier ("iPhone19,4"); in the simulator, the
    /// model it simulates.
    static var modelIdentifier: String? {
        if let sim = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] { return sim }
        var info = utsname()
        uname(&info)
        let id = withUnsafeBytes(of: &info.machine) { raw in
            String(decoding: raw.prefix(while: { $0 != 0 }), as: UTF8.self)
        }
        return id.isEmpty ? nil : id
    }

    /// The density for a model identifier and a screen's native size in pixels.
    static func density(model id: String?, pixels: CGSize) -> Density {
        let w = Int(pixels.width.rounded()), h = Int(pixels.height.rounded())
        let short = min(w, h), long = max(w, h)
        func matches(_ d: Display) -> Bool { d.short == short && d.long == long }

        if let id, let model = models[id] {
            let display = model.displays.count == 1 ? model.displays[0] : model.displays.first(where: matches)
            if let display {
                let name = display.note.map { "\(model.name)（\($0)）" } ?? model.name
                return Density(ppi: display.ppi, source: name, assumed: false)
            }
        }
        // Unknown identifier: a known resolution has the same density on
        // every model that uses it.
        for model in models.values {
            if let display = model.displays.first(where: matches) {
                return Density(ppi: display.ppi, source: "\(short)×\(long) の画面", assumed: true)
            }
        }
        return Density(ppi: fallbackPPI, source: "不明な機種", assumed: true)
    }

    static func density(of screen: UIScreen) -> Density {
        density(model: modelIdentifier, pixels: screen.nativeBounds.size)
    }

    static func pointsPerMM(_ density: Density, screen: UIScreen) -> CGFloat {
        density.ppi / screen.nativeScale / 25.4
    }
}
