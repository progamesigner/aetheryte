import AetheryteKit
import AppKit
import SwiftUI

/// Shared system colours and the launcher's own surfaces.
enum Theme {
    static let success = Color.green
    static let warning = Color.orange
    static let error = Color.red
    static let bannerInk = Color.white
    static let bannerControl = Color.black.opacity(0.4)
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

/// The toolbar sits over glass on macOS 26. The popover always has its own opaque background.
enum WorldColors {
    /// nil keeps the template glyph in the title bar's normal foreground colour.
    static func button(_ summary: FeedsModel.WorldsSummary, dark: Bool, glass: Bool, ok: NSColor?) -> NSColor? {
        switch summary {
        case .maintenance: return .systemRed
        case .loading, .unavailable: return nil
        case .normal:
            if !glass, let ok { return ok }
            return NSColor(hex: glass || dark ? 0x6CCB5F : 0x1F7A35)
        }
    }

    /// Design ok/danger tones, each at least 4.5:1 on the popover's card background.
    static let ok = Color.dynamic(light: 0x1F7A35, dark: 0x34C759)
    static let danger = Color.dynamic(light: 0xC42B1C, dark: 0xFF6B6B)
    /// An opaque card, so the banner behind the popover cannot wash out the status colours.
    static let card = Color.dynamic(light: 0xF7F7F8, dark: 0x2A2B2F)

    static func dot(_ status: Int) -> Color {
        status == 0 ? danger : ok
    }

    static func text(_ status: Int) -> Color {
        switch status {
        case 0: danger
        case 2, 3: ok
        default: .primary
        }
    }
}

/// The current theme's colours for the views; nil keeps the system's own.
struct Look: Equatable {
    var tint: Color?
    var accent: Color { tint ?? .accentColor }
    var primary: Color = .primary
    var onAccent: Color = .white
    var link: Color = .accentColor
    var secondary: Color = .secondary
    var window: Color?
    var card = Color(nsColor: .quaternarySystemFill)
    var frame = Color(nsColor: .separatorColor)
    var frameWidth: CGFloat = 1
    var ok: NSColor?

    /// An inactive window loses its accent fill, so its label needs the system foreground.
    func actionLabel(enabled: Bool, window: ControlActiveState) -> Color {
        guard enabled else { return secondary }
        return window == .inactive ? .primary : onAccent
    }

    init(_ theme: LauncherTheme?, dark: Bool) {
        if let colors = theme?.accent(dark: dark) {
            tint = Color(css: colors.accent)
            onAccent = Color(css: colors.onAccent)
            link = Color(css: colors.link)
        }
        if let surfaces = theme?.surfaces {
            primary = Color(css: surfaces.text)
            window = Color(css: surfaces.window)
            card = Color(css: surfaces.card)
            frame = Color(css: surfaces.frame)
            frameWidth = surfaces.frameWidth
            secondary = Color(css: surfaces.secondary)
            ok = NSColor(css: surfaces.ok)
        }
    }
}

extension EnvironmentValues {
    @Entry var look: Look = Look(nil, dark: false)
}

/// Colours and typesets a window's content, at once when another theme or language is picked.
struct Themed: ViewModifier {
    @ObservedObject var themes: ThemeModel
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        let look = Look(themes.current, dark: colorScheme == .dark)
        content
            .foregroundStyle(look.primary)
            .tint(look.tint)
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

/// Return activates the default action in a sheet or popover.
struct DefaultButton: View {
    let title: String
    let action: () -> Void

    var body: some View {
        Button(title, action: action).keyboardShortcut(.defaultAction)
    }
}

enum PanelAction { case primary, secondary }

extension View {
    func secondaryText() -> some View { modifier(SecondaryText()) }

    func controlLabel(_ title: String, help: String? = nil) -> some View {
        self.help(help ?? title).accessibilityLabel(title)
    }

    func titleBarButton(_ title: String, help: String? = nil, width: CGFloat = 32) -> some View {
        buttonStyle(.borderless)
            // The toolbar's dark glass needs the system foreground even on light themes.
            .foregroundStyle(Color.primary)
            .font(.system(size: 15))
            .frame(width: width, height: 28)
            .contentShape(Rectangle())
            .controlLabel(title, help: help)
    }

    func panelButton(_ action: PanelAction) -> some View {
        Group {
            if #available(macOS 26, *) {
                if action == .primary {
                    buttonStyle(.glassProminent)
                } else {
                    buttonStyle(.glass)
                }
            } else if action == .primary {
                buttonStyle(.borderedProminent)
            } else {
                buttonStyle(.bordered)
            }
        }
        .controlSize(.extraLarge)
        .buttonBorderShape(.roundedRectangle(radius: Theme.glass ? 10 : 6))
    }
}

/// A theme's line drawing, stroked in one colour and scaled to fit.
struct LineArt: View {
    let path: String
    let color: Color

    var body: some View {
        if let image = Self.motif(path, size: 24, line: 1.3) {
            Image(nsImage: image)
                .resizable()
                .renderingMode(.template)
                .aspectRatio(contentMode: .fit)
                .foregroundStyle(color)
                .accessibilityHidden(true)
        }
    }

    @MainActor
    static func motif(_ path: String, size: Double, line: Double) -> NSImage? {
        image(path, box: CGSize(width: 24, height: 24), pad: 2, scale: size / 24, line: line)
    }

    private struct Template: Hashable {
        let path: String
        let width, height: CGFloat
        let pad, scale, line: Double
    }

    /// Only the bundled catalogue and fixed drawing sizes enter this cache. Tint is applied later.
    @MainActor private static var templates: [Template: NSImage] = [:]

    @MainActor
    static func image(_ path: String, box: CGSize, pad: Double, scale: Double, line: Double) -> NSImage? {
        let (width, height) = (box.width + 2 * pad, box.height + 2 * pad)
        let key = Template(path: path, width: width, height: height, pad: pad, scale: scale, line: line)
        if let image = templates[key] { return image }
        let svg = """
            <svg xmlns="http://www.w3.org/2000/svg" width="\(width * scale)" height="\(height * scale)" \
            viewBox="\(-pad) \(-pad) \(width) \(height)" fill="none" stroke="black" stroke-width="\(line / scale)" \
            stroke-linecap="round" stroke-linejoin="round"><path d="\(path)"/></svg>
            """
        let image = NSImage(data: Data(svg.utf8))
        image?.isTemplate = true
        templates[key] = image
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
    init(css: String) {
        self.init(nsColor: NSColor(css: css))
    }

    static func dynamic(light: UInt32, dark: UInt32) -> Color {
        Color(nsColor: .dynamic(light: light, dark: dark))
    }
}
