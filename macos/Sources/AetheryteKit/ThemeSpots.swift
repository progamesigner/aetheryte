import CoreGraphics

/// The main window's parts in points from its top left corner, for placing a festival's motifs.
public struct ThemeLayout: Encodable {
    struct Area: Encodable {
        let x, y, w, h: Double

        init(_ rect: CGRect) {
            (x, y, w, h) = (rect.minX, rect.minY, rect.width, rect.height)
        }
    }

    let width, height, titleHeight: Double
    let titleTaken: [[Double]]
    let banner, news, login: Area

    /// The title bar is not part of the content here, so it gets no motifs.
    public init(size: CGSize, banner: CGRect, news: CGRect, login: CGRect) {
        (width, height, titleHeight) = (size.width, size.height, 0)
        titleTaken = [[0, size.width]]
        self.banner = Area(banner)
        self.news = Area(news)
        self.login = Area(login)
    }
}

/// One motif to stroke, turned clockwise by `turn` degrees around its centre.
public struct ThemeSpot: Decodable, Equatable, Sendable {
    public let x, y, size, turn, line, opacity: Double
    /// For the part of it over a card.
    public let cardOpacity: Double

    /// The spots from the core's JSON; an unreadable reply gives none.
    static func decode(_ json: String) -> [ThemeSpot] {
        struct Reply: Decodable { let result: [ThemeSpot] }
        return JSON.decode(Reply.self, from: json)?.result ?? []
    }
}
