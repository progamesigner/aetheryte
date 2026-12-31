import Foundation

public struct CoreState: Decodable, Equatable, Sendable {
    public let state: String
    public let profile: String?
}

public struct CoreEvent: Decodable, Equatable, Sendable {
    public let type: String
    public let kind: String?
    public let message: String?
}

/// Mirrors the Rust `Intent` enum. Login secrets never enter the state machine.
public enum Intent: Encodable, Equatable, Sendable {
    case start(args: [String])
    case updateChecked(needsPatch: Bool)
    case patchFinished
    case submitLogin
    case loginSucceeded(sessionId: String, remainSeconds: Int64, subscriptionType: Int64)
    case gameStarted(pid: UInt32)
    case gameExited(exitCode: Int32)
    case syncFinished
    case fail(kind: String, message: String)
    case retry
    case reset

    private enum Key: String, CodingKey {
        case type, args, needsPatch, email, password, otp, recaptchaToken
        case sessionId, remainSeconds, subscriptionType, pid, exitCode, kind, message
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: Key.self)
        switch self {
        case .start(let args):
            try c.encode("start", forKey: .type)
            try c.encode(args, forKey: .args)
        case .updateChecked(let needsPatch):
            try c.encode("update_checked", forKey: .type)
            try c.encode(needsPatch, forKey: .needsPatch)
        case .patchFinished:
            try c.encode("patch_finished", forKey: .type)
        case .submitLogin:
            try c.encode("submit_login", forKey: .type)
            for key in [Key.email, .password, .otp, .recaptchaToken] { try c.encode("", forKey: key) }
        case .loginSucceeded(let id, let remain, let sub):
            try c.encode("login_succeeded", forKey: .type)
            try c.encode(id, forKey: .sessionId)
            try c.encode(remain, forKey: .remainSeconds)
            try c.encode(sub, forKey: .subscriptionType)
        case .gameStarted(let pid):
            try c.encode("game_started", forKey: .type)
            try c.encode(pid, forKey: .pid)
        case .gameExited(let code):
            try c.encode("game_exited", forKey: .type)
            try c.encode(code, forKey: .exitCode)
        case .syncFinished:
            try c.encode("sync_finished", forKey: .type)
        case .fail(let kind, let message):
            try c.encode("fail", forKey: .type)
            try c.encode(kind, forKey: .kind)
            try c.encode(message, forKey: .message)
        case .retry:
            try c.encode("retry", forKey: .type)
        case .reset:
            try c.encode("reset", forKey: .type)
        }
    }
}

public struct LoginRequest: Encodable, CustomStringConvertible, Sendable {
    public var email: String
    public var password: String
    public var otp: String
    public var recaptchaToken: String
    public var preEncodedHex = true
    public var description: String { "LoginRequest(<redacted>)" }

    public init(email: String, password: String, otp: String, recaptchaToken: String) {
        self.email = email
        self.password = password
        self.otp = otp
        self.recaptchaToken = recaptchaToken
    }
}

public struct LoginSession: Decodable, Equatable, Sendable {
    public let sessionId: String
    public let remainSeconds: Int64
    public let subscriptionType: Int64
}

public struct LoginResponse: Decodable, Sendable {
    public let ok: Bool
    public let error: Message?
    public let session: LoginSession?
}

public enum MacArch: String, Codable, CaseIterable, Sendable {
    case x86_64Rosetta = "x86_64_rosetta"
    case arm64Fex = "arm64_fex"
}

public struct WineRequest: Encodable, Sendable {
    public var dataDir: String
    public var arch: MacArch

    public init(dataDir: String, arch: MacArch) {
        self.dataDir = dataDir
        self.arch = arch
    }
}

public enum HostSupport: String, Decodable, Sendable {
    case supported, rosettaMissing = "rosetta_missing", macosTooOld = "macos_too_old"
    case unsupportedHost = "unsupported_host"
}

public struct WineStatus: Decodable, Equatable, Sendable {
    public let host: HostSupport
    public var recommended: MacArch = .x86_64Rosetta
    public let runtimeReady: Bool
    public let prefixReady: Bool
    public let archive: String
    public let downloadBytes: Int64
}

public struct InstallProgress: Decodable, Equatable, Sendable {
    public let stage: String
    public let downloaded: Int64?
    public let total: Int64?
}

/// What the game is drawn with, the same for every region and profile on this Mac.
public struct GraphicsSettings: Codable, Equatable, Sendable {
    public enum Resolution: String, Codable, CaseIterable, Sendable {
        case standard, metalfx, retina
    }

    /// Frames per second; 0 sets no limit.
    public var frameLimit = 0
    public var resolution: Resolution?
    public var hud = false
    public var gameMode = true
    public var leftOptionIsAlt = true
    public var rightOptionIsAlt = true
    public var leftCommandIsCtrl = true
    public var rightCommandIsCtrl = true

    private enum LegacyCodingKeys: String, CodingKey {
        case optionIsAlt, commandIsCtrl
    }

    public init() {}

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let legacy = try decoder.container(keyedBy: LegacyCodingKeys.self)
        frameLimit = try c.decodeIfPresent(Int.self, forKey: .frameLimit) ?? 0
        resolution = try c.decodeIfPresent(Resolution.self, forKey: .resolution)
        hud = try c.decodeIfPresent(Bool.self, forKey: .hud) ?? false
        gameMode = try c.decodeIfPresent(Bool.self, forKey: .gameMode) ?? true
        let optionIsAlt = try legacy.decodeIfPresent(Bool.self, forKey: .optionIsAlt) ?? true
        let commandIsCtrl = try legacy.decodeIfPresent(Bool.self, forKey: .commandIsCtrl) ?? true
        leftOptionIsAlt = try c.decodeIfPresent(Bool.self, forKey: .leftOptionIsAlt) ?? optionIsAlt
        rightOptionIsAlt = try c.decodeIfPresent(Bool.self, forKey: .rightOptionIsAlt) ?? optionIsAlt
        leftCommandIsCtrl = try c.decodeIfPresent(Bool.self, forKey: .leftCommandIsCtrl) ?? commandIsCtrl
        rightCommandIsCtrl = try c.decodeIfPresent(Bool.self, forKey: .rightCommandIsCtrl) ?? commandIsCtrl
    }

    /// The limits macOS can keep: a display shows each frame for a whole number of refreshes.
    public static func frameLimits(refreshRates: [Int], current: Int) -> [Int] {
        let even = refreshRates.flatMap { rate in
            (1...4).filter { rate.isMultiple(of: $0) }.map { rate / $0 }.filter { $0 >= 30 }
        }
        // One picked on another display stays in the list, so the menu can show it.
        return Set(even + [current]).subtracting([0]).sorted()
    }
}

/// Matches the Rust `GameRun` spec: Wine needs the app data folder that holds runtime and prefix.
public struct GameRunRequest: Encodable, Sendable {
    public struct Runtime: Encodable, Sendable {
        public let kind = "wine_mac"
        public let arch: MacArch
    }

    public var gameDir: String
    public var userPath: String?
    public var sessionId: String
    public var runtime: Runtime
    public var dataDir: String
    public var graphics: GraphicsSettings

    public init(
        gameDir: String, userPath: String?, sessionId: String, arch: MacArch, dataDir: String,
        graphics: GraphicsSettings = GraphicsSettings()
    ) {
        self.gameDir = gameDir
        self.userPath = userPath
        self.sessionId = sessionId
        self.runtime = Runtime(arch: arch)
        self.dataDir = dataDir
        self.graphics = graphics
    }
}

/// The installation folder holds `game/`; region picks the patch server.
public struct PatchRequest: Encodable, Sendable {
    public var region = "taiwan"
    public var gameDir: String
    /// Allows installing the whole game into an empty folder, or resuming such an install.
    public var installGame = false

    public init(gameDir: String, installGame: Bool = false) {
        self.gameDir = gameDir
        self.installGame = installGame
    }
}

/// `stage` is checking, downloading or applying; byte counts cover the whole update.
public struct PatchProgress: Decodable, Equatable, Sendable {
    public let stage: String
    public let index: Int?
    public let count: Int?
    public let name: String?
    public let downloaded: Int64?
    public let total: Int64?
    public let bytesPerSecond: Int64?
    public let etaSeconds: Int64?
}

public struct PatchCheck: Decodable, Equatable, Sendable {
    public struct Installed: Decodable, Equatable, Sendable {
        public let game: String?
    }

    public struct Patch: Decodable, Equatable, Sendable {
        public let repository: String
        public let version: String
    }

    public let needsPatch: Bool
    public let installed: Installed
    public let patches: [Patch]?
    public let totalBytes: Int64
    /// installed, empty or installing; empty and installing wait for the user to install.
    public let state: String?
    public let installedBytes: Int64?
}

/// What installing the game into the chosen folder takes, shown before the user agrees.
public struct InstallOffer: Equatable, Sendable {
    public let resume: Bool
    public let downloadBytes: Int64
    public let installedBytes: Int64
}

public struct PatchCheckResult: Decodable, Sendable {
    public let ok: Bool
    public let error: Message?
    public let result: PatchCheck?
}

public struct CallResult: Decodable, Sendable {
    public let ok: Bool
    public let error: Message?
    public let status: WineStatus?
    public let exitCode: Int32?
}

/// One profile's sync: its UserPath, the shared sync folder, and the local base record.
public struct SyncSpec: Encodable, Equatable, Sendable {
    public var userPath: String
    public var store: String
    public var profile: String
    public var stateFile: String
    public var machine: String

    public init(userPath: String, store: String, profile: String, stateFile: String, machine: String) {
        self.userPath = userPath
        self.store = store
        self.profile = profile
        self.stateFile = stateFile
        self.machine = machine
    }
}

public enum SyncSide: String, Codable, Sendable {
    case local, remote
}

/// Hashes are nil when the file is absent on that side.
public struct ConflictFile: Decodable, Equatable, Sendable {
    public let path: String
    public let base: String?
    public let local: String?
    public let remote: String?
    public let change: Message

    public var localChanged: Bool { local != base }
    public var remoteChanged: Bool { remote != base }
}

public struct SyncConflict: Decodable, Equatable, Sendable {
    public let revision: String
    public let files: [ConflictFile]
}

public enum SyncOutcome: Decodable, Equatable, Sendable {
    case upToDate
    case localAhead
    case pulled
    case pushed
    case conflict(SyncConflict)

    private enum Key: String, CodingKey { case outcome }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Key.self)
        switch try c.decode(String.self, forKey: .outcome) {
        case "up_to_date": self = .upToDate
        case "local_ahead": self = .localAhead
        case "pulled": self = .pulled
        case "pushed": self = .pushed
        case "conflict": self = .conflict(try SyncConflict(from: decoder))
        case let other:
            throw DecodingError.dataCorruptedError(forKey: .outcome, in: c, debugDescription: other)
        }
    }
}

public struct SyncResult: Decodable, Sendable {
    public let ok: Bool
    public let error: Message?
    public let result: SyncOutcome?
}

/// One world of the region; `status` 0 maintenance, 1 normal, 2 special, 3 preferred, 4 congested.
public struct World: Decodable, Equatable, Sendable {
    public let name: String
    public let status: Int
    public let canCreate: Bool

    public init(name: String, status: Int, canCreate: Bool) {
        self.name = name
        self.status = status
        self.canCreate = canCreate
    }
}

public struct NewsFeed: Decodable, Equatable, Sendable {
    public struct Banner: Decodable, Equatable, Sendable {
        public let image: String
        public let link: String
    }

    public struct Item: Decodable, Equatable, Sendable {
        public let title: String
        public let date: String
        /// event, update, maint or other.
        public let category: String
        public let link: String
        public let pinned: Bool
    }

    public let banners: [Banner]
    public let items: [Item]
}

/// The official site's pages for a region.
public struct RegionLinks: Decodable, Equatable, Sendable {
    public let member: String
    public let store: String
    public let upgrade: String
    public let news: String
}

/// The `{"ok":…,"result":…,"error":…}` reply of the feed calls.
public struct FeedResult<T: Decodable & Sendable>: Decodable, Sendable {
    public let ok: Bool
    public let error: Message?
    public let result: T?
}

public protocol CoreAPI: Sendable {
    @discardableResult func dispatch(_ intent: Intent) -> [CoreEvent]
    func state() -> CoreState
    func login(_ request: LoginRequest) -> LoginResponse
    func wineStatus(_ request: WineRequest) -> CallResult
    func installWine(_ request: WineRequest, progress: @escaping @Sendable (InstallProgress) -> Void) -> CallResult
    func openWinecfg(_ request: WineRequest) -> CallResult
    func rebuildWinePrefix(_ request: WineRequest) -> CallResult
    func runGame(_ request: GameRunRequest, started: @escaping @Sendable (UInt32) -> Void) -> CallResult
    func syncPull(_ spec: SyncSpec) -> SyncResult
    func syncPush(_ spec: SyncSpec) -> SyncResult
    func syncResolve(_ spec: SyncSpec, revision: String, choices: [String: SyncSide]) -> SyncResult
    func patchCheck(_ request: PatchRequest) -> PatchCheckResult
    /// The folder to suggest when none is set: the platform's equivalent of the official one.
    func defaultGameDir() -> String?
    func installPatch(_ request: PatchRequest, progress: @escaping @Sendable (PatchProgress) -> Void) -> CallResult
    /// Blocking network calls; nil result when the region is unsupported or the fetch failed.
    func worlds(region: String) -> [World]?
    func news(region: String) -> NewsFeed?
    func regionLinks(region: String) -> RegionLinks?
}

enum JSON {
    static func encode<T: Encodable>(_ value: T) -> String {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        guard let data = try? encoder.encode(value) else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }

    /// Resolve requests carry file paths as keys, which the snake_case strategy would rewrite.
    static func resolveRequest(_ spec: SyncSpec, revision: String, choices: [String: SyncSide]) -> String {
        let object: [String: Any] = [
            "user_path": spec.userPath, "store": spec.store, "profile": spec.profile,
            "state_file": spec.stateFile,
            "machine": spec.machine, "revision": revision, "choices": choices.mapValues(\.rawValue),
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: object) else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }

    static func decode<T: Decodable>(_ type: T.Type, from text: String) -> T? {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return try? decoder.decode(type, from: Data(text.utf8))
    }
}

/// One region's profile, default settings and sync record folders, as the core places them.
public struct RegionLayout: Equatable, Sendable {
    public let profiles: URL
    public let defaultUserDir: URL
    public let syncState: URL

    public init(profiles: URL, defaultUserDir: URL, syncState: URL) {
        self.profiles = profiles
        self.defaultUserDir = defaultUserDir
        self.syncState = syncState
    }
}
