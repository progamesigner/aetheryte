import AppKit
import SwiftUI

/// Title bar glyphs ported from the design's 24×24 world-status.svg (v3) and official-menu.svg.
enum TitleBarGlyph {
    /// The quest ring for world status: six swept flames around a round hole (even-odd).
    static let worldStatus: Path = {
        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x, y: y) }
        var path = Path()
        // The SVG's arcs on the r 7 band are converted to cubic curves.
        path.move(to: p(12, 5))
        path.addCurve(to: p(13.42, 5.14), control1: p(12.48, 5), control2: p(12.95, 5.04))
        path.addQuadCurve(to: p(22.02, 6.56), control: p(16.3, 3.62))
        path.addQuadCurve(to: p(17.67, 7.89), control: p(19.3, 8.5))
        path.addCurve(to: p(18.06, 8.5), control1: p(17.81, 8.09), control2: p(17.94, 8.29))
        path.addCurve(to: p(18.64, 9.8), control1: p(18.3, 8.91), control2: p(18.49, 9.35))
        path.addQuadCurve(to: p(21.72, 17.96), control: p(21.41, 11.53))
        path.addQuadCurve(to: p(18.39, 14.85), control: p(18.69, 16.57))
        path.addCurve(to: p(18.06, 15.5), control1: p(18.29, 15.07), control2: p(18.18, 15.29))
        path.addCurve(to: p(17.23, 16.65), control1: p(17.82, 15.91), control2: p(17.55, 16.3))
        path.addQuadCurve(to: p(11.7, 23.4), control: p(17.11, 19.91))
        path.addQuadCurve(to: p(12.72, 18.96), control: p(11.38, 20.08))
        path.addCurve(to: p(12, 19), control1: p(12.48, 18.98), control2: p(12.24, 19))
        path.addCurve(to: p(10.58, 18.86), control1: p(11.52, 19), control2: p(11.05, 18.96))
        path.addQuadCurve(to: p(1.98, 17.44), control: p(7.7, 20.38))
        path.addQuadCurve(to: p(6.33, 16.11), control: p(4.7, 15.5))
        path.addCurve(to: p(5.94, 15.5), control1: p(6.19, 15.91), control2: p(6.06, 15.71))
        path.addCurve(to: p(5.36, 14.2), control1: p(5.7, 15.09), control2: p(5.51, 14.65))
        path.addQuadCurve(to: p(2.28, 6.04), control: p(2.59, 12.47))
        path.addQuadCurve(to: p(5.61, 9.15), control: p(5.31, 7.43))
        path.addCurve(to: p(5.94, 8.5), control1: p(5.71, 8.93), control2: p(5.82, 8.71))
        path.addCurve(to: p(6.77, 7.35), control1: p(6.18, 8.09), control2: p(6.45, 7.7))
        path.addQuadCurve(to: p(12.3, 0.6), control: p(6.89, 4.09))
        path.addQuadCurve(to: p(11.28, 5.04), control: p(12.62, 3.92))
        path.addCurve(to: p(12, 5), control1: p(11.52, 5.02), control2: p(11.76, 5))
        path.closeSubpath()
        path.addEllipse(in: CGRect(x: 6.6, y: 6.6, width: 10.8, height: 10.8))
        return path
    }()

    /// The crystal for the official site menu: an outline with a facet, stroked at 1.5 of 24.
    private static let officialMenu: Path = {
        var path = Path()
        path.addLines([
            CGPoint(x: 12, y: 2.5), CGPoint(x: 17.6, y: 6.3), CGPoint(x: 18.4, y: 14.6),
            CGPoint(x: 12, y: 21.5), CGPoint(x: 5.6, y: 14.6), CGPoint(x: 6.4, y: 6.3),
        ])
        path.closeSubpath()
        path.addLines([
            CGPoint(x: 9.7, y: 8.6), CGPoint(x: 14.3, y: 8.6), CGPoint(x: 15.1, y: 13.2),
            CGPoint(x: 12, y: 16.6), CGPoint(x: 8.9, y: 13.2),
        ])
        path.closeSubpath()
        return path
    }()

    // A borderless Menu can show the black template pixels even on dark glass.
    @MainActor
    static func officialMenuImage(dark: Bool, glass: Bool) -> NSImage {
        let scheme: ColorScheme = glass || dark ? .dark : .light
        return image(officialMenu, .stroke, size: 16, color: .labelColor, scheme: scheme)
    }

    enum Style { case fill, stroke }

    /// A crisp image at `size` points. A nil colour makes a template that follows the foreground.
    @MainActor
    static func image(_ path: Path, _ style: Style, size: CGFloat, color: NSColor?, scheme: ColorScheme = .light) -> NSImage {
        let scaled = path.applying(CGAffineTransform(scaleX: size / 24, y: size / 24))
        let ink = Color(nsColor: color ?? .black)
        let view = Group {
            switch style {
            case .fill:
                scaled.fill(ink, style: FillStyle(eoFill: true))
            case .stroke:
                scaled.stroke(ink, style: StrokeStyle(lineWidth: 1.5 * size / 24, lineCap: .round, lineJoin: .round))
            }
        }
        .frame(width: size, height: size)
        let renderer = ImageRenderer(content: view.environment(\.colorScheme, scheme))
        renderer.scale = 2
        let image = renderer.nsImage ?? NSImage()
        image.isTemplate = color == nil
        return image
    }
}
