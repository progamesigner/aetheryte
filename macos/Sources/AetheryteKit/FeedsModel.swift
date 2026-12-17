import Foundation

/// Region data around the login: world status, news and the official site's links.
@MainActor
public final class FeedsModel: ObservableObject {
    /// The last non-empty list; a failed or empty refresh keeps it. nil until one loads.
    @Published public private(set) var worlds: [World]?
    @Published public private(set) var worldsFailed = false
    @Published public private(set) var worldsUpdated: Date?
    /// nil while loading; `newsFailed` tells a failure apart.
    @Published public private(set) var news: NewsFeed?
    @Published public private(set) var newsFailed = false
    @Published public private(set) var links: RegionLinks?

    public let region: String
    private let core: CoreAPI

    public init(core: CoreAPI, region: String = "taiwan") {
        self.core = core
        self.region = region
    }

    /// The toolbar button's state: red only when a world is in maintenance.
    public enum WorldsSummary: Equatable, Sendable {
        case loading, unavailable, maintenance, normal
    }

    /// Unavailable only until a non-empty list loads; after that the last good list stands.
    public var worldsSummary: WorldsSummary {
        guard let worlds else { return worldsFailed ? .unavailable : .loading }
        return worlds.contains { $0.status == 0 } ? .maintenance : .normal
    }

    /// Fetches the three feeds in parallel off the main thread.
    public func load() async {
        let core = core
        let region = region
        async let worlds = Self.background { core.worlds(region: region) }
        async let news = Self.background { core.news(region: region) }
        async let links = Self.background { core.regionLinks(region: region) }
        self.links = await links
        apply(worlds: await worlds)
        let feed = await news
        self.news = feed
        newsFailed = feed == nil
    }

    /// World status changes during maintenance, so the popover refreshes it on open.
    public func reloadWorlds() async {
        let core = core
        let region = region
        apply(worlds: await Self.background { core.worlds(region: region) })
    }

    private func apply(worlds fetched: [World]?) {
        guard let fetched, !fetched.isEmpty else {
            worldsFailed = true
            return
        }
        worldsFailed = false
        worlds = fetched
        worldsUpdated = Date()
    }

    private static func background<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async { continuation.resume(returning: work()) }
        }
    }
}
