import AetheryteKit
import SwiftUI

/// The parts of the main window a festival's motifs are placed around.
enum ArtPart { case banner, news, login }

struct ArtFrames: PreferenceKey {
    static let space = "main window"
    static let defaultValue: [ArtPart: CGRect] = [:]

    static func reduce(value: inout [ArtPart: CGRect], nextValue: () -> [ArtPart: CGRect]) {
        value.merge(nextValue()) { $1 }
    }
}

extension View {
    func artPart(_ part: ArtPart) -> some View {
        background(GeometryReader { space in
            Color.clear.preference(key: ArtFrames.self, value: [part: space.frame(in: .named(ArtFrames.space))])
        })
    }
}

/// A festival's motifs around the main window, behind everything in it.
struct FestivalArt: View {
    let motif: String
    let frames: [ArtPart: CGRect]
    @Environment(\.look) private var look

    var body: some View {
        Canvas { context, size in
            guard let banner = frames[.banner], let news = frames[.news], let login = frames[.login] else { return }
            let spots = CoreBridge.themeSpots(ThemeLayout(size: size, banner: banner, news: news, login: login))
            let card = Path(roundedRect: login, cornerRadius: Theme.cardRadius)
            var outside = Path(CGRect(origin: .zero, size: size))
            outside.addPath(card)
            draw(spots, in: context, clip: outside) { $0.opacity }
            draw(spots, in: context, clip: card) { $0.cardOpacity }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func draw(
        _ spots: [ThemeSpot], in context: GraphicsContext, clip: Path, opacity: (ThemeSpot) -> Double
    ) {
        var clipped = context
        clipped.clip(to: clip, style: FillStyle(eoFill: true))
        for spot in spots {
            guard let image = LineArt.motif(motif, size: spot.size, line: spot.line) else { continue }
            var one = clipped
            one.translateBy(x: spot.x, y: spot.y)
            one.rotate(by: .degrees(spot.turn))
            one.opacity = opacity(spot)
            let (width, height) = (image.size.width, image.size.height)
            let area = CGRect(x: -width / 2, y: -height / 2, width: width, height: height)
            // A canvas does not tint template images, so the colour replaces what was drawn.
            one.drawLayer { layer in
                layer.draw(Image(nsImage: image), in: area)
                layer.blendMode = .sourceIn
                layer.fill(Path(area), with: .color(look.link))
            }
        }
    }
}
