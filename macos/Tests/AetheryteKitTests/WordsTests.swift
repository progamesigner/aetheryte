import Foundation
import XCTest

@testable import AetheryteKit

@MainActor
final class WordsTests: XCTestCase {
    override func tearDown() async throws { await MainActor.run { Words.shared.pick("zh-TW") } }

    func testFollowsTheSystemUntilALanguageIsPicked() {
        for (system, language) in [("zh-Hant-TW", "zh-TW"), ("zh-Hans-CN", "zh-TW"), ("ja-JP", "ja"), ("ko-KR", "en"), ("", "en")] {
            let words = Words(system: { system })
            words.start(defaults: MemorySettings())
            XCTAssertEqual(words.language, language, system)
            XCTAssertEqual(words.saved, "")
        }
    }

    func testAPickAppliesAtOnceAndIsKept() {
        let settings = MemorySettings()
        let words = Words(system: { "zh-Hant-TW" })
        words.start(defaults: settings)
        words.pick("en")
        XCTAssertEqual(words.texts["login.start"], "Start Game")
        XCTAssertEqual(settings.object(forKey: Words.systemKey) as? [String], ["en"])
        let relaunched = Words(system: { "zh-Hant-TW" })
        relaunched.start(defaults: settings)
        XCTAssertEqual(relaunched.language, "en")
        relaunched.pick("")
        XCTAssertEqual(relaunched.language, "zh-TW")
        XCTAssertNil(settings.string(forKey: Words.key))
        XCTAssertNil(settings.object(forKey: Words.systemKey))
    }

    func testAnErrorOnScreenFollowsTheLanguage() throws {
        struct Reply: Decodable { let error: Message }
        let json = #"{"error":{"key":"patch.failed","args":{"error":{"key":"error.disk_space","args":{"need":"3.0","free":"{need}"}}}}}"#
        let error = try XCTUnwrap(JSON.decode(Reply.self, from: json)).error
        XCTAssertEqual(error.shown, "遊戲更新失敗：磁碟空間不足：更新約需 3.0 GB，但遊戲資料夾所在的磁碟只剩 {need} GB。")
        Words.shared.pick("en")
        XCTAssertEqual(
            error.shown,
            "Game update failed: Not enough disk space. The update needs about 3.0 GB, but the game folder’s disk has {need} GB left.")
        XCTAssertEqual(JSON.decode(Reply.self, from: #"{"error":"wrong code"}"#)?.error.shown, "wrong code")
    }

    func testSentencesTakeASpaceOnlyAfterAFullStop() {
        XCTAssertEqual(sentences("One.", "Two."), "One. Two.")
        XCTAssertEqual(sentences("一。", "二。"), "一。二。")
    }
}
