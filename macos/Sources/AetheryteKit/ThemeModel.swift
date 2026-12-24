import Combine
import Foundation

/// One theme from the core's catalogue; the fields follow aetheryte_themes_json.
public struct LauncherTheme: Decodable, Equatable, Identifiable, Sendable {
    public enum Group: String, Decodable, Sendable { case general, game, festival }
    public enum Scheme: String, Decodable, Sendable { case light, dark }

    /// Colours as `#RRGGBB`.
    public struct Surfaces: Decodable, Equatable, Sendable {
        public let window, card, field, line, frame, text, secondary, ok: String
        public let frameWidth: Double
    }

    public struct Accent: Decodable, Equatable, Sendable {
        public let accent, onAccent, link: String
    }

    /// SVG path data to stroke: `motif` is 24 × 24, `scene` 320 × 92.
    public struct Art: Decodable, Equatable, Sendable {
        public let motif, scene: String
    }

    public let id: String
    public let group: Group
    public let name: String
    public let description: String
    /// nil follows the system.
    public let scheme: Scheme?
    public let surfaces: Surfaces?
    public let light: Accent?
    public let dark: Accent?
    public let art: Art?
    public let swatch: [String]

    public func accent(dark isDark: Bool) -> Accent? { isDark ? dark : light }

    /// The catalogue from the core's JSON; an unreadable reply gives none.
    static func decode(_ json: String) -> [LauncherTheme] {
        struct Reply: Decodable { let result: [LauncherTheme] }
        return JSON.decode(Reply.self, from: json)?.result ?? []
    }
}

/// The picked theme; it applies at once and is kept for the whole launcher, not per region.
@MainActor
public final class ThemeModel: ObservableObject {
    static let key = "theme"

    public let all: [LauncherTheme]
    @Published public private(set) var current: LauncherTheme?
    private let defaults: UserDefaults

    public init(all: [LauncherTheme], defaults: UserDefaults) {
        self.all = all
        self.defaults = defaults
        current = Self.find(defaults.string(forKey: Self.key), in: all)
    }

    public func pick(_ id: String) {
        current = Self.find(id, in: all)
        defaults.set(current?.id, forKey: Self.key)
    }

    /// The first theme follows the system; a missing or unknown id gets it.
    private static func find(_ id: String?, in all: [LauncherTheme]) -> LauncherTheme? {
        all.first { $0.id == id } ?? all.first
    }
}
