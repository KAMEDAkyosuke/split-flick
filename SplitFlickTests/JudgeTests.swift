import XCTest
@testable import SplitFlick

final class KanaTests: XCTestCase {
    func testModify() {
        XCTAssertEqual(Kana.modify("か", "゛"), "が")
        XCTAssertEqual(Kana.modify("が", "゛"), "か")
        XCTAssertEqual(Kana.modify("ば", "゜"), "ぱ")
        XCTAssertEqual(Kana.modify("つ", "小"), "っ")
        XCTAssertEqual(Kana.modify("づ", "小"), "っ")
        XCTAssertEqual(Kana.modify("か", "゜"), "か")
        XCTAssertEqual(Kana.base("ぴ"), "ひ")
    }

    func testLocate() {
        XCTAssertEqual(Kana.locate("う")?.0, KeyPos(row: 0, col: 0))
        XCTAssertEqual(Kana.locate("う")?.1, .north)
        XCTAssertEqual(Kana.locate("よ")?.1, .south)
        XCTAssertNil(Kana.locate("が"))
    }

    func testWordsAreTypeable() {
        for w in Words.all {
            for ch in w.reading {
                XCTAssertNotNil(Kana.locate(ch) ?? Kana.locate(Kana.base(ch)), "\(ch) in \(w.reading.joined())")
                XCTAssertTrue(("ぁ"..."ゖ").contains(ch) || ch == "ー", "\(ch) is not hiragana or ー")
            }
        }
    }
}

final class JudgeTests: XCTestCase {
    func testPlainAndModified() {
        var j = Judge(reading: "がっこう".map { String($0) })
        XCTAssertEqual(j.input("か"), .pending)
        XCTAssertEqual(j.hint?.0, Kana.modifierKey)
        XCTAssertEqual(j.input("゛"), .advanced)
        XCTAssertEqual(j.input("つ"), .pending)
        XCTAssertEqual(j.input("小"), .advanced)
        XCTAssertEqual(j.input("さ"), .miss)
        XCTAssertEqual(j.input("こ"), .advanced)
        XCTAssertEqual(j.input("う"), .advanced)
        XCTAssertTrue(j.finished)
    }

    func testPaViaBa() {
        var j = Judge(reading: ["ぱ"])
        XCTAssertEqual(j.input("は"), .pending)
        XCTAssertEqual(j.input("゛"), .pending)
        XCTAssertEqual(j.hint?.1, .west)          // ゜ is ← on the ゛゜ key
        XCTAssertEqual(j.input("゜"), .advanced)
    }

    func testModifierWithoutPendingIsMiss() {
        var j = Judge(reading: ["か"])
        XCTAssertEqual(j.input("゛"), .miss)
        XCTAssertEqual(j.input("く"), .miss)
        XCTAssertEqual(j.input("か"), .advanced)
    }
}

final class ScreenMetricsTests: XCTestCase {
    func testKnownModel() {
        let d = ScreenMetrics.density(model: "iPhone12,1", pixels: CGSize(width: 828, height: 1792))
        XCTAssertEqual(d.ppi, 326)
        XCTAssertEqual(d.source, "iPhone 11")
        XCTAssertFalse(d.assumed)
    }

    func testDuoPicksTheDisplayInUse() {
        let inner = ScreenMetrics.density(model: "iPhone19,4", pixels: CGSize(width: 1878, height: 2670))
        let outer = ScreenMetrics.density(model: "iPhone19,4", pixels: CGSize(width: 2034, height: 1398))
        XCTAssertEqual(inner.ppi, 430)
        XCTAssertEqual(outer.ppi, 460)
        XCTAssertEqual(outer.source, "iPhone Duo（外側画面）")
    }

    func testUnknownModelFallsBackToResolution() {
        let d = ScreenMetrics.density(model: "iPhone99,1", pixels: CGSize(width: 1080, height: 2340))
        XCTAssertEqual(d.ppi, 476)
        XCTAssertTrue(d.assumed)
    }

    func testUnknownEverything() {
        let d = ScreenMetrics.density(model: nil, pixels: CGSize(width: 1000, height: 2000))
        XCTAssertEqual(d.ppi, ScreenMetrics.fallbackPPI)
        XCTAssertTrue(d.assumed)
    }

    func testThisSimulatorIsKnown() throws {
        let id = try XCTUnwrap(ScreenMetrics.modelIdentifier)
        XCTAssertNotNil(ScreenMetrics.models[id], id)
    }
}

final class PadLayoutTests: XCTestCase {
    func testPadsAreAlwaysRealSize() {
        let ppmm: CGFloat = 460 / 3 / 25.4
        for (w, h): (CGFloat, CGFloat) in [(667, 375), (844, 390), (874, 402), (956, 440)] {
            let l = PadLayout(size: CGSize(width: w, height: h), device: .controller, pointsPerMM: ppmm)
            XCTAssertEqual(l.side, 34.5 * ppmm, accuracy: 0.001)
            XCTAssertGreaterThanOrEqual(l.leftPad.minX, 0)
            XCTAssertLessThanOrEqual(l.rightPad.maxX, w)
            XCTAssertLessThan(l.leftPad.maxX, l.rightPad.minX)
            XCTAssertGreaterThanOrEqual(l.top, 0)
        }
    }

    func testDuoInnerDisplayAsTheSimulatorReportsIt() {
        let d = ScreenMetrics.density(model: "iPhone19,4", pixels: CGSize(width: 2853, height: 2007))
        XCTAssertEqual(d.source, "iPhone Duo（内側画面）")
        XCTAssertFalse(d.assumed)
    }
}
