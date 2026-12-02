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
