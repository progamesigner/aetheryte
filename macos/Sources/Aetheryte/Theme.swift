import AetheryteKit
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

    /// The login page's CSS variables, resolved for the given appearance; a theme's colours win.
    static func webVars(for appearance: NSAppearance, theme: LauncherTheme?) -> [String: String] {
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
        if let accent = theme?.accent(dark: appearance.isDark) { vars["--ae-focus"] = accent.link }
        if let surfaces = theme?.surfaces {
            vars["--ae-text"] = surfaces.text
            vars["--ae-text-secondary"] = surfaces.secondary
            vars["--ae-field-bg"] = surfaces.field
            vars["--ae-field-border"] = surfaces.line
            vars["--ae-field-border-bottom"] = surfaces.line
        }
        return vars
    }
}

/// The current theme's colours for the views; nil keeps the system's own.
struct Look: Equatable {
    var accent: Color = .accentColor
    var onAccent: Color = .white
    var link: Color = .accentColor
    var secondary: Color = .secondary
    var window: Color?
    var card: Color?
    var frame: Color?
    var frameWidth: CGFloat = 1
    var ok: NSColor?

    init() {}

    init(_ theme: LauncherTheme?, dark: Bool) {
        if let colors = theme?.accent(dark: dark) {
            accent = Color(nsColor: NSColor(css: colors.accent))
            onAccent = Color(nsColor: NSColor(css: colors.onAccent))
            link = Color(nsColor: NSColor(css: colors.link))
        }
        if let surfaces = theme?.surfaces {
            window = Color(nsColor: NSColor(css: surfaces.window))
            card = Color(nsColor: NSColor(css: surfaces.card))
            frame = Color(nsColor: NSColor(css: surfaces.frame))
            frameWidth = surfaces.frameWidth
            secondary = Color(nsColor: NSColor(css: surfaces.secondary))
            ok = NSColor(css: surfaces.ok)
        }
    }
}

private struct LookKey: EnvironmentKey {
    static let defaultValue = Look()
}

extension EnvironmentValues {
    var look: Look {
        get { self[LookKey.self] }
        set { self[LookKey.self] = newValue }
    }
}

/// Colours and typesets a window's content, at once when another theme or language is picked.
struct Themed: ViewModifier {
    @ObservedObject var themes: ThemeModel
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        let theme = themes.current
        let look = Look(theme, dark: colorScheme == .dark)
        content
            .foregroundStyle(theme?.surfaces.map { Color(nsColor: NSColor(css: $0.text)) } ?? .primary)
            .tint(theme?.accent(dark: colorScheme == .dark) == nil ? nil : look.accent)
            .environment(\.look, look)
            // Chinese and Japanese draw many shared characters differently.
            .typesettingLanguage(Locale.Language(identifier: Words.shared.language))
            .background { look.window?.ignoresSafeArea() }
    }
}

/// `.secondary` fades the primary colour inside forms and buttons, too pale on the beige theme.
private struct SecondaryText: ViewModifier {
    @Environment(\.look) private var look

    func body(content: Content) -> some View { content.foregroundStyle(look.secondary) }
}

extension View {
    func secondaryText() -> some View { modifier(SecondaryText()) }
}

/// A theme's line drawing, stroked in one colour and scaled to fit.
struct LineArt: View {
    let path: String
    let size: CGSize
    let color: Color

    var body: some View {
        if let image = Self.image(path, box: size, pad: 2, scale: 1, line: 1.3) {
            Image(nsImage: image)
                .resizable()
                .renderingMode(.template)
                .aspectRatio(contentMode: .fit)
                .foregroundStyle(color)
                .accessibilityHidden(true)
        }
    }

    /// A motif `size` points wide with lines of `line` points, plus room for them around it.
    @MainActor
    static func motif(_ path: String, size: Double, line: Double) -> NSImage? {
        let key = "\(size) \(line) \(path)"
        if let image = motifs[key] { return image }
        let image = image(path, box: CGSize(width: 24, height: 24), pad: 2, scale: size / 24, line: line)
        motifs[key] = image
        return image
    }

    /// The core uses a fixed set of sizes, so this stays small.
    @MainActor private static var motifs: [String: NSImage] = [:]

    /// AppKit reads SVG path data; as a template image it takes the view's colour.
    static func image(_ path: String, box: CGSize, pad: Double, scale: Double, line: Double) -> NSImage? {
        let (width, height) = (box.width + 2 * pad, box.height + 2 * pad)
        let svg = """
            <svg xmlns="http://www.w3.org/2000/svg" width="\(width * scale)" height="\(height * scale)" \
            viewBox="\(-pad) \(-pad) \(width) \(height)" fill="none" stroke="black" stroke-width="\(line / scale)" \
            stroke-linecap="round" stroke-linejoin="round"><path d="\(path)"/></svg>
            """
        let image = NSImage(data: Data(svg.utf8))
        image?.isTemplate = true
        return image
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

    /// `#RRGGBB` from the core's catalogue, whose tests check the format.
    convenience init(css: String) {
        self.init(hex: UInt32(css.dropFirst(), radix: 16) ?? 0)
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
