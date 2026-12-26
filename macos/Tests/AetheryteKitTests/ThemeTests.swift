import AetheryteKit
import AppKit
import SwiftUI
import XCTest
@testable import Aetheryte

@MainActor
final class ThemeTests: XCTestCase {
    func testAccentAndLabelFollowAppearanceAndWindowState() {
        XCTAssertFalse(CoreBridge.themes.isEmpty)
        for theme in CoreBridge.themes {
            for dark in [false, true] {
                let look = Look(theme, dark: dark)
                let colors = theme.accent(dark: dark)
                XCTAssertEqual(look.tint, colors.map { Color(nsColor: NSColor(css: $0.accent)) })
                XCTAssertEqual(look.accent, look.tint ?? .accentColor)
                XCTAssertEqual(look.primary, theme.surfaces.map { Color(css: $0.text) } ?? .primary)
                XCTAssertEqual(look.secondary, theme.surfaces.map { Color(css: $0.secondary) } ?? .secondary)
                XCTAssertEqual(look.card, theme.surfaces.map { Color(css: $0.card) } ?? Color(nsColor: .quaternarySystemFill))
                XCTAssertEqual(look.frame, theme.surfaces.map { Color(css: $0.frame) } ?? Color(nsColor: .separatorColor))
                XCTAssertEqual(look.frameWidth, CGFloat(theme.surfaces?.frameWidth ?? 1))
                XCTAssertEqual(look.link, colors.map { Color(nsColor: NSColor(css: $0.link)) } ?? .accentColor)
                let ink = colors.map { Color(nsColor: NSColor(css: $0.onAccent)) } ?? .white
                for state in [ControlActiveState.key, .active, .inactive] {
                    XCTAssertEqual(look.actionLabel(enabled: false, window: state), look.secondary)
                    XCTAssertEqual(look.actionLabel(enabled: true, window: state), state == .inactive ? .primary : ink)
                }
            }
        }
    }

    func testWorldButtonUsesTheThemeOnlyOnAnOpaqueToolbar() {
        for dark in [false, true] {
            for glass in [false, true] {
                func color(_ summary: FeedsModel.WorldsSummary) -> NSColor? {
                    WorldColors.button(summary, dark: dark, glass: glass, ok: .purple)
                }
                XCTAssertEqual(color(.normal), glass ? NSColor(hex: 0x6CCB5F) : .purple)
                XCTAssertEqual(color(.maintenance), .systemRed)
                XCTAssertNil(color(.loading))
                XCTAssertNil(color(.unavailable))
            }
        }
    }

    func testTemplateReuseKeepsSceneAndMotifGeometrySeparate() throws {
        let art = try XCTUnwrap(CoreBridge.themes.compactMap(\.art).first)
        let small = try XCTUnwrap(LineArt.motif(art.motif, size: 24, line: 1.3))
        let square = CGSize(width: 24, height: 24)
        let same = LineArt.image(art.motif, box: square, pad: 2, scale: 1, line: 1.3)
        XCTAssertTrue(small === same)
        XCTAssertTrue(small.isTemplate)
        XCTAssertFalse(small === LineArt.image(art.motif, box: square, pad: 0, scale: 1, line: 1.3))
        XCTAssertFalse(small === LineArt.motif(art.motif, size: 24, line: 1.5))
        XCTAssertFalse(small === LineArt.motif(art.motif, size: 14, line: 1.3))
        let box = CGSize(width: 320, height: 92)
        XCTAssertFalse(small === LineArt.image(art.motif, box: box, pad: 2, scale: 1, line: 1.3))
        let scene = try XCTUnwrap(LineArt.image(art.scene, box: box, pad: 0, scale: 1.125, line: 1.2))
        XCTAssertTrue(scene === LineArt.image(art.scene, box: box, pad: 0, scale: 1.125, line: 1.2))
        XCTAssertFalse(scene === LineArt.image(art.motif, box: box, pad: 0, scale: 1.125, line: 1.2))
    }
}
