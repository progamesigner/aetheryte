import XCTest
@testable import AetheryteKit

@MainActor
final class ThemeModelTests: XCTestCase {
    private var defaults: UserDefaults!
    private let suite = "ThemeModelTests"

    override func setUp() async throws {
        defaults = UserDefaults(suiteName: suite)
        defaults.removePersistentDomain(forName: suite)
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suite)
    }

    func testTheCoresCatalogueDecodes() throws {
        let themes = CoreBridge.themes
        XCTAssertEqual(themes.count, 16)
        XCTAssertEqual(themes.first?.id, "system")
        let classic = try XCTUnwrap(themes.first { $0.id == "classic-ff" })
        XCTAssertEqual(classic.scheme, .dark)
        XCTAssertEqual(classic.surfaces?.window, "#22009C")
        XCTAssertEqual(classic.accent(dark: true)?.onAccent, "#FFFFFF")
        let starlight = try XCTUnwrap(themes.first { $0.id == "starlight" })
        XCTAssertNil(starlight.scheme)
        XCTAssertNotEqual(starlight.accent(dark: true), starlight.accent(dark: false))
        XCTAssertNotNil(starlight.art)
    }

    func testANewOrUpdatedInstallFollowsTheSystemAndAPickIsKept() {
        let first = ThemeModel(all: CoreBridge.themes, defaults: defaults)
        XCTAssertEqual(first.current?.id, "system")
        first.pick("starlight")
        XCTAssertEqual(ThemeModel(all: CoreBridge.themes, defaults: defaults).current?.id, "starlight")
    }

    func testAThemeFromANewerVersionFollowsTheSystem() {
        defaults.set("not-yet-known", forKey: ThemeModel.key)
        XCTAssertEqual(ThemeModel(all: CoreBridge.themes, defaults: defaults).current?.id, "system")
    }

    func testTheCorePlacesMotifsAroundTheWindow() throws {
        let spots = CoreBridge.themeSpots(ThemeLayout(
            size: CGSize(width: 1100, height: 788), banner: CGRect(x: 0, y: 0, width: 1100, height: 367),
            news: CGRect(x: 20, y: 383, width: 704, height: 385), login: CGRect(x: 740, y: 383, width: 360, height: 385)))
        let large = try XCTUnwrap(spots.first)
        XCTAssertEqual(large.x, 1056)
        XCTAssertEqual(large.cardOpacity, 0.4)
        // A banner without margins and a title bar outside the content leave only the lower half.
        XCTAssertEqual(spots.count, 16)
        XCTAssertTrue(spots.dropFirst().allSatisfy { $0.y > 367 })
    }
}
