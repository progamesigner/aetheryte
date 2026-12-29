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

    func testDownloadLabelKeepsItsWidthAcrossDigitChanges() {
        func width(_ percent: Int) -> CGFloat {
            let text = t("update.downloading", ["percent": String(percent)])
            let view = UpdatePill.labelText(text, downloading: true).monospacedDigit()
            return NSHostingView(rootView: view).fittingSize.width
        }
        defer { Words.shared.pick("zh-TW") }
        for language in ["zh-TW", "en", "ja"] {
            Words.shared.pick(language)
            XCTAssertEqual(width(9), width(10))
            XCTAssertEqual(width(99), width(100))
        }
    }

    func testPatchProgressKeepsItsSizeAsNumbersChange() {
        let width = LoginPanel.width - 32
        func size(_ done: Int64?, _ speed: Int64?, _ eta: Int64?) -> CGSize {
            let view = ProgressBlock(title: "Patch", done: done, total: 1_073_000_000, speed: speed, eta: eta)
            return NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: width, height: 0))
        }
        defer { Words.shared.pick("zh-TW") }
        for language in ["zh-TW", "en", "ja"] {
            Words.shared.pick(language)
            let start = size(0, nil, nil)
            XCTAssertEqual(start.width, width)
            XCTAssertEqual(size(nil, nil, nil), start)
            XCTAssertEqual(size(1_060_000_000, 128_000_000, 35999), start)
            XCTAssertEqual(size(1_073_000_000, nil, nil), start)
        }
    }

    func testOfficialMenuDrawsLightInkOnGlassAndDarkToolbars() throws {
        for glass in [false, true] {
            for dark in [false, true] {
                let image = TitleBarGlyph.officialMenuImage(dark: dark, glass: glass)
                XCTAssertFalse(image.isTemplate)
                let bitmap = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(image.tiffRepresentation)))
                var samples = 0
                for y in 0..<bitmap.pixelsHigh {
                    for x in 0..<bitmap.pixelsWide {
                        guard let pixel = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.deviceGray),
                              pixel.alphaComponent > 0.7 else { continue }
                        XCTAssertEqual(pixel.whiteComponent, glass || dark ? 1 : 0, accuracy: 0.02)
                        samples += 1
                    }
                }
                XCTAssertGreaterThan(samples, 0)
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
