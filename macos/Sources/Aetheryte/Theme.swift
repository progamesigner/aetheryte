import AppKit
import SwiftUI

/// Design tokens that have no system color; the rest map to NSColor semantic colors.
enum Theme {
    static let hero = Color.dynamic(light: 0xDDE6F3, dark: 0x2E3A52)
    static let field = NSColor.dynamic(light: 0xFFFFFF, dark: 0x1A1B1E)
    static let fieldBorder = NSColor.dynamic(light: 0xC6C6CC, dark: 0x4A4B52)
    static let iconCell = NSColor(name: nil) { $0.isDark ? .white.withAlphaComponent(0.06) : .black.withAlphaComponent(0.05) }
    static let avatar = Color(red: 0x5E / 255, green: 0x5C / 255, blue: 0xE6 / 255)

    /// macOS 26 draws Liquid Glass with larger radii; macOS 15 keeps the opaque look.
    static var glass: Bool {
        if #available(macOS 26, *) { true } else { false }
    }

    static var cardRadius: CGFloat { glass ? 18 : 12 }
    static var bannerRadius: CGFloat { glass ? 0 : 12 }

    /// The login page's CSS variables, resolved for the given appearance.
    static func webVars(for appearance: NSAppearance) -> [String: String] {
        var vars: [String: String] = [:]
        appearance.performAsCurrentDrawingAppearance {
            vars = [
                "--ae-font": #"-apple-system, BlinkMacSystemFont, "PingFang TC", "Hiragino Sans", sans-serif"#,
                "--ae-text": NSColor.labelColor.css,
                "--ae-text-secondary": NSColor.secondaryLabelColor.css,
                "--ae-field-bg": field.css,
                "--ae-field-border": fieldBorder.css,
                "--ae-field-border-bottom": fieldBorder.css,
                "--ae-focus": NSColor.controlAccentColor.css,
                "--ae-focus-style": "ring",
                "--ae-icon-cell": iconCell.css,
                "--ae-warning": NSColor.systemOrange.css,
                "--ae-error": NSColor.systemRed.css,
                "--ae-success": NSColor.systemGreen.css,
                "--ae-radius": glass ? "12px" : "6px",
                "--ae-field-height": glass ? "36px" : "34px",
            ]
        }
        return vars
    }
}

extension NSAppearance {
    var isDark: Bool { bestMatch(from: [.aqua, .darkAqua]) == .darkAqua }
}

extension NSColor {
    static func dynamic(light: UInt32, dark: UInt32) -> NSColor {
        NSColor(name: nil) { NSColor(hex: $0.isDark ? dark : light) }
    }

    convenience init(hex: UInt32) {
        self.init(
            srgbRed: CGFloat(hex >> 16 & 0xFF) / 255, green: CGFloat(hex >> 8 & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
    }

    /// Resolved against the current drawing appearance.
    var css: String {
        guard let c = usingColorSpace(.sRGB) else { return "currentColor" }
        let rgb = [c.redComponent, c.greenComponent, c.blueComponent].map { Int(($0 * 255).rounded()) }
        return "rgba(\(rgb[0]), \(rgb[1]), \(rgb[2]), \(String(format: "%.3g", c.alphaComponent)))"
    }
}

extension Color {
    static func dynamic(light: UInt32, dark: UInt32) -> Color {
        Color(nsColor: .dynamic(light: light, dark: dark))
    }
}
