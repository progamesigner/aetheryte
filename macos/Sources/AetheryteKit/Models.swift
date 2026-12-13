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
    public let error: String?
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

    public init(gameDir: String, userPath: String?, sessionId: String, arch: MacArch, dataDir: String) {
        self.gameDir = gameDir
        self.userPath = userPath
        self.sessionId = sessionId
        self.runtime = Runtime(arch: arch)
        self.dataDir = dataDir
    }
}

public struct CallResult: Decodable, Sendable {
    public let ok: Bool
    public let error: String?
    public let status: WineStatus?
    public let exitCode: Int32?
}

public protocol CoreAPI: Sendable {
    @discardableResult func dispatch(_ intent: Intent) -> [CoreEvent]
    func state() -> CoreState
    func login(_ request: LoginRequest) -> LoginResponse
    func wineStatus(_ request: WineRequest) -> CallResult
    func installWine(_ request: WineRequest, progress: @escaping @Sendable (InstallProgress) -> Void) -> CallResult
    func runGame(_ request: GameRunRequest, started: @escaping @Sendable (UInt32) -> Void) -> CallResult
}

enum JSON {
    static func encode<T: Encodable>(_ value: T) -> String {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        guard let data = try? encoder.encode(value) else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }

    static func decode<T: Decodable>(_ type: T.Type, from text: String) -> T? {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return try? decoder.decode(type, from: Data(text.utf8))
    }
}
