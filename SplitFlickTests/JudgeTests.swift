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

final class InputModeTests: XCTestCase {
    func testEveryModesWordsAreTypeableOnItsKeypad() {
        for mode in InputMode.allCases {
            XCTAssertFalse(Words.of(mode).isEmpty)
            for w in Words.of(mode) {
                XCTAssertTrue(Prompt.typeable(w.reading.joined(), in: mode), "\(w.reading.joined()) in \(mode)")
            }
        }
    }

    func testCase() {
        XCTAssertEqual(Kana.modify("a", Kana.caseAction), "A")
        XCTAssertEqual(Kana.modify("A", Kana.caseAction), "a")
        XCTAssertEqual(Kana.modify("1", Kana.caseAction), "1")
        XCTAssertEqual(Kana.modify("か", Kana.caseAction), "か")
        XCTAssertEqual(Kana.base("D"), "d")
        XCTAssertEqual(Kana.locate("c", in: .alpha)?.1, .north)
        XCTAssertNil(Kana.locate("c"))
        XCTAssertEqual(Kana.locate("%", in: .symbol)?.0, KeyPos(row: 0, col: 1))
    }

    func testCapitalNeedsTheCaseKey() {
        var j = Judge(reading: ["D", "4"], mode: .alpha)
        XCTAssertEqual(j.hint?.0, KeyPos(row: 0, col: 2))    // def
        XCTAssertEqual(j.input("d"), .pending)
        XCTAssertEqual(j.hint?.0, Kana.modifierKey)          // a/A
        XCTAssertEqual(j.hint?.1, .tap)
        XCTAssertEqual(j.input(Kana.caseAction), .advanced)
        XCTAssertEqual(j.hint?.0, KeyPos(row: 1, col: 0))    // ghi4
        XCTAssertEqual(j.input("4"), .advanced)
        XCTAssertTrue(j.finished)
    }
}

@MainActor
final class GameModeTests: XCTestCase {
    func testStartGivesTheModesWords() {
        let defaults = UserDefaults.standard
        let saved = ["mode", "aiWords"].map { ($0, defaults.object(forKey: $0)) }
        defer { for (k, v) in saved { defaults.set(v, forKey: k) } }

        let game = Game()
        game.aiWords = true                  // only for kana
        for mode in [InputMode.alpha, .symbol] {
            game.mode = mode
            game.start()
            XCTAssertFalse(game.preparing)
            XCTAssertTrue(Words.of(mode).contains(game.prompt), "\(game.prompt.reading.joined()) in \(mode)")
            XCTAssertTrue(Words.of(mode).contains(game.nextPrompt))
            XCTAssertEqual(game.judge.mode, mode)
            game.quit()
        }
        game.aiWords = false
        game.mode = .kana
        game.start()
        XCTAssertTrue(Words.all.contains(game.prompt))
        game.quit()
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

final class PhraseFilterTests: XCTestCase {
    func testAccepts() {
        XCTAssertNil(PhraseFilter.check(reading: "みしっくでた", display: "ミシック出た"))
        XCTAssertNil(PhraseFilter.check(reading: "へるたいど", display: "ヘルタイド"))
        XCTAssertNil(PhraseFilter.check(reading: "でぃあぶろ", display: "Diablo IV"))
        XCTAssertNil(PhraseFilter.check(reading: "よろしく", display: nil))
    }

    func testRejects() {
        XCTAssertEqual(PhraseFilter.check(reading: "あ", display: nil), .length)
        XCTAssertEqual(PhraseFilter.check(reading: "ゲーム", display: nil), .untypeable)
        XCTAssertEqual(PhraseFilter.check(reading: "ーー", display: nil), .untypeable)
        XCTAssertEqual(PhraseFilter.check(reading: "わーーーーい", display: nil), .repeated)
        XCTAssertEqual(PhraseFilter.check(reading: "はやくしね", display: nil), .blocked)
        XCTAssertEqual(PhraseFilter.check(reading: "かす", display: nil), .blocked)
        XCTAssertNil(PhraseFilter.check(reading: "かすたむ", display: "カスタム"))
        XCTAssertEqual(PhraseFilter.check(reading: "ざんねん", display: "雑魚乙"), .blocked)
        XCTAssertEqual(PhraseFilter.check(reading: "ないす", display: "ナイス😀"), .display)
        XCTAssertEqual(PhraseFilter.check(reading: "ないす", display: "ナイスです"), .mismatch)
        XCTAssertEqual(PhraseFilter.check(reading: "みしっくでた", display: "レジェ出た"), .mismatch)
    }

    func testBuiltInWordsPass() {
        for w in Words.all {
            XCTAssertNil(PhraseFilter.check(reading: w.reading.joined(), display: w.display), w.reading.joined())
        }
    }
}

final class PhraseFilterLengthTests: XCTestCase {
    func testReadingUpTo20() {
        XCTAssertNil(PhraseFilter.check(reading: "ないすどろっぷをげっとしました", display: "ナイスドロップをゲットしました"))
        XCTAssertNil(PhraseFilter.check(reading: String(repeating: "あい", count: 10), display: nil))
        XCTAssertEqual(PhraseFilter.check(reading: String(repeating: "あい", count: 10) + "う", display: nil), .length)
    }
}

final class ReadingTests: XCTestCase {
    func testReadings() {
        XCTAssertEqual(Reading.of("ミシック出た"), "みしっくでた")
        XCTAssertEqual(Reading.of("ワールドボス"), "わーるどぼす")
        XCTAssertEqual(Reading.of("離席します"), "りせきします")
        XCTAssertEqual(Reading.of("オンラインで迷子、助けて"), "おんらいんでまいごたすけて")
        XCTAssertEqual(Reading.of("ちょっと待って、サーバー落ちてるよ"), "ちょっとまってさーばーおちてるよ")
        XCTAssertNil(Reading.of("Diablo IVでボスを倒したよ"))
    }
}

final class HiraganaTests: XCTestCase {
    func testKeepsLongVowel() {
        XCTAssertEqual(Reading.hiragana("ワールドボス"), "わーるどぼす")
        XCTAssertEqual(Reading.hiragana("ヴァ出た"), "ゔぁ出た")
        XCTAssertNil(PhraseFilter.check(reading: "わーるどぼす", display: "ワールドボス"))
    }
}

final class DescriptionTests: XCTestCase {
    func testDescriptionsAreRejected() {
        XCTAssertEqual(PhraseFilter.check(reading: "ないすどろっぷのちゃっと", display: "ナイスドロップのチャット"), .description)
        XCTAssertEqual(PhraseFilter.check(reading: "おんらいんげーむのちゃっと", display: "オンラインゲームのチャット"), .description)
        XCTAssertEqual(PhraseFilter.check(reading: "げんていあいてむのわだい", display: "限定アイテムの話題"), .description)
        XCTAssertEqual(PhraseFilter.check(reading: "おだいでのかいわ", display: "お題での会話"), .description)
        XCTAssertNil(PhraseFilter.check(reading: "ちゃっとでほうこくします", display: "チャットで報告します"))
        XCTAssertNil(PhraseFilter.check(reading: "ぱらごんでちょうせいちゅう", display: "パラゴンで調整中"))
    }
}

final class BlockedAtWordStartTests: XCTestCase {
    func testAcrossWordsIsFine() {
        XCTAssertNil(PhraseFilter.check(reading: "みしっくそうび", display: "ミシック装備"))
    }

    func testAtWordStartIsBlocked() {
        XCTAssertEqual(PhraseFilter.check(reading: "くそげーだね", display: "くそげーだね"), .blocked)
        XCTAssertEqual(PhraseFilter.check(reading: "はやくしね", display: "はやくしね"), .blocked)
        XCTAssertEqual(PhraseFilter.check(reading: "はやくしね", display: nil), .blocked)
        XCTAssertEqual(PhraseFilter.check(reading: "かす", display: "カス"), .blocked)
    }
}
