import CAetheryte
import Foundation

public struct CoreBridgeError: Error, LocalizedError {
    public var errorDescription: String? { "aetheryte_ffi did not start" }
}

/// Thin wrapper over the C ABI; the Rust side serializes access with its own mutex.
public final class CoreBridge: CoreAPI, @unchecked Sendable {
    /// The full version, prerelease included, from the core this app was built with.
    public static let version = String(cString: aetheryte_version())

    /// Every theme, the one that follows the system first.
    public static let themes = LauncherTheme.decode(take(aetheryte_themes_json()))

    public static func themeSpots(_ layout: ThemeLayout) -> [ThemeSpot] {
        ThemeSpot.decode(take(aetheryte_theme_spots_json(JSON.encode(layout))))
    }

    static func texts(saved: String, system: String) -> Words.Reply {
        let request = JSON.encode(["saved": saved, "system": system, "platform": "mac"])
        struct Reply: Decodable { let result: Words.Reply }
        guard let reply = JSON.decode(Reply.self, from: take(aetheryte_texts_json(request)))
        else { fatalError("the core gave no texts") }
        return reply.result
    }

    private let handle: OpaquePointer

    public init() throws {
        guard let created = aetheryte_create() else { throw CoreBridgeError() }
        handle = created
    }

    deinit { aetheryte_destroy(handle) }

    @discardableResult
    public func dispatch(_ intent: Intent) -> [CoreEvent] {
        let out = Self.take(aetheryte_dispatch_json(handle, JSON.encode(intent)))
        return JSON.decode([CoreEvent].self, from: out) ?? []
    }

    public func state() -> CoreState {
        let out = Self.take(aetheryte_state_json(handle))
        return JSON.decode(CoreState.self, from: out) ?? CoreState(state: "error", profile: nil)
    }

    public func login(_ request: LoginRequest) -> LoginResponse {
        let out = Self.take(aetheryte_login_json(JSON.encode(request)))
        return Self.reply(LoginResponse.self, out)
    }

    public func wineStatus(_ request: WineRequest) -> CallResult {
        Self.result(Self.take(aetheryte_wine_status_json(JSON.encode(request))))
    }

    public func installWine(
        _ request: WineRequest,
        progress: @escaping @Sendable (InstallProgress) -> Void
    ) -> CallResult {
        let out = Self.withSink({ json in
            if let event = JSON.decode(InstallProgress.self, from: json) { progress(event) }
        }) { callback, context in
            aetheryte_wine_install_json(JSON.encode(request), callback, context)
        }
        return Self.result(out)
    }

    public func openWinecfg(_ request: WineRequest) -> CallResult {
        Self.result(Self.take(aetheryte_wine_open_winecfg_json(JSON.encode(request))))
    }

    public func rebuildWinePrefix(_ request: WineRequest) -> CallResult {
        Self.result(Self.take(aetheryte_wine_rebuild_prefix_json(JSON.encode(request))))
    }

    public func runGame(
        _ request: GameRunRequest,
        started: @escaping @Sendable (UInt32) -> Void
    ) -> CallResult {
        struct Started: Decodable { let pid: UInt32 }
        let out = Self.withSink({ json in
            if let event = JSON.decode(Started.self, from: json) { started(event.pid) }
        }) { callback, context in
            aetheryte_run_game_json(JSON.encode(request), callback, context)
        }
        return Self.result(out)
    }

    public func syncPull(_ spec: SyncSpec) -> SyncResult {
        Self.syncResult(Self.take(aetheryte_sync_pull_json(JSON.encode(spec))))
    }

    public func syncPush(_ spec: SyncSpec) -> SyncResult {
        Self.syncResult(Self.take(aetheryte_sync_push_json(JSON.encode(spec))))
    }

    public func syncResolve(_ spec: SyncSpec, revision: String, choices: [String: SyncSide]) -> SyncResult {
        let request = JSON.resolveRequest(spec, revision: revision, choices: choices)
        return Self.syncResult(Self.take(aetheryte_sync_resolve_json(request)))
    }

    public func patchCheck(_ request: PatchRequest) -> PatchCheckResult {
        let out = Self.take(aetheryte_patch_check_json(JSON.encode(request)))
        return Self.reply(PatchCheckResult.self, out)
    }

    public func defaultGameDir() -> String? {
        struct Reply: Decodable { let result: String? }
        let out = Self.take(aetheryte_default_game_dir_json(#"{"region":"taiwan"}"#))
        return JSON.decode(Reply.self, from: out)?.result
    }

    /// The region's folders, after the core moved Taiwan's pre-0.4.0 ones; nil if it could not answer.
    public static func regionLayout(home: URL, data: URL) -> RegionLayout? {
        struct Folders: Decodable { let profiles: String; let defaultUserDir: String; let syncState: String }
        struct Reply: Decodable { let result: Folders }
        let request = JSON.encode(["region": "taiwan", "home": home.path, "data": data.path])
        guard let folders = JSON.decode(Reply.self, from: take(aetheryte_region_layout_json(request)))?.result
        else { return nil }
        return RegionLayout(
            profiles: URL(fileURLWithPath: folders.profiles),
            defaultUserDir: URL(fileURLWithPath: folders.defaultUserDir),
            syncState: URL(fileURLWithPath: folders.syncState))
    }

    public func installPatch(
        _ request: PatchRequest,
        progress: @escaping @Sendable (PatchProgress) -> Void
    ) -> CallResult {
        let out = Self.withSink({ json in
            if let event = JSON.decode(PatchProgress.self, from: json) { progress(event) }
        }) { callback, context in
            aetheryte_patch_install_json(JSON.encode(request), callback, context)
        }
        return Self.result(out)
    }

    public func worlds(region: String) -> [World]? {
        Self.feed([World].self, Self.take(aetheryte_worlds_json(Self.regionRequest(region))))
    }

    public func news(region: String) -> NewsFeed? {
        Self.feed(NewsFeed.self, Self.take(aetheryte_news_json(Self.regionRequest(region))))
    }

    public func regionLinks(region: String) -> RegionLinks? {
        Self.feed(RegionLinks.self, Self.take(aetheryte_region_links_json(Self.regionRequest(region))))
    }

    private static func regionRequest(_ region: String) -> String {
        JSON.encode(["region": region])
    }

    private static func feed<T: Decodable & Sendable>(_ type: T.Type, _ text: String) -> T? {
        JSON.decode(FeedResult<T>.self, from: text)?.result
    }

    private static func syncResult(_ text: String) -> SyncResult {
        reply(SyncResult.self, text)
    }

    private final class Sink {
        let handler: (String) -> Void
        init(_ handler: @escaping (String) -> Void) { self.handler = handler }
    }

    /// Passes a retained Swift closure through the C `void *context` for the call's duration.
    fileprivate static func withSink(
        _ handler: @escaping (String) -> Void,
        _ call: (AetheryteEventFn, UnsafeMutableRawPointer) -> UnsafeMutablePointer<CChar>?
    ) -> String {
        let context = Unmanaged.passRetained(Sink(handler)).toOpaque()
        defer { Unmanaged<Sink>.fromOpaque(context).release() }
        let callback: AetheryteEventFn = { json, context in
            guard let json, let context else { return }
            Unmanaged<Sink>.fromOpaque(context).takeUnretainedValue().handler(String(cString: json))
        }
        return take(call(callback, context))
    }

    /// A reply this app cannot read counts as a failed call.
    fileprivate static func reply<T: Decodable>(_ type: T.Type, _ text: String) -> T {
        let unreadable = #"{"ok":false,"error":{"key":"error.internal","args":{"detail":"unreadable reply"}}}"#
        return JSON.decode(type, from: text) ?? JSON.decode(type, from: unreadable)!
    }

    fileprivate static func result(_ text: String) -> CallResult {
        reply(CallResult.self, text)
    }

    fileprivate static func take(_ ptr: UnsafeMutablePointer<CChar>?) -> String {
        guard let ptr else { return "" }
        defer { aetheryte_free_string(ptr) }
        return String(cString: ptr)
    }
}

extension CoreBridge: SecretAPI {
    private struct SecretReply: Decodable { let ok: Bool; let result: String?; let kind: String? }

    private func secret(_ request: [String: String]) -> Result<String?, SecretFailure> {
        let out = Self.take(aetheryte_secret_json(JSON.encode(request)))
        guard let reply = JSON.decode(SecretReply.self, from: out) else { return .failure(SecretFailure(kind: "failed")) }
        return reply.ok ? .success(reply.result) : .failure(SecretFailure(kind: reply.kind ?? "failed"))
    }

    public func read(_ kind: Secret, of account: String) -> Result<String?, SecretFailure> {
        secret(["op": "get", "account": account, "kind": kind.rawValue])
    }

    public func write(_ value: String, as kind: Secret, of account: String) -> Result<Void, SecretFailure> {
        secret(["op": "set", "account": account, "kind": kind.rawValue, "value": value]).map { _ in }
    }

    public func delete(_ kind: Secret, of account: String) -> Result<Void, SecretFailure> {
        secret(["op": "delete", "account": account, "kind": kind.rawValue]).map { _ in }
    }

    private struct CodeReply: Decodable { let ok: Bool; let result: OneTimeCode?; let kind: String? }

    private func code(_ request: [String: String]) -> Result<OneTimeCode?, SecretFailure> {
        let out = Self.take(aetheryte_secret_json(JSON.encode(request)))
        guard let reply = JSON.decode(CodeReply.self, from: out) else { return .failure(SecretFailure(kind: "failed")) }
        return reply.ok ? .success(reply.result) : .failure(SecretFailure(kind: reply.kind ?? "failed"))
    }

    public func totpCode(account: String) -> Result<OneTimeCode?, SecretFailure> {
        code(["op": "code", "account": account])
    }

    public func previewTotp(_ key: String) -> OneTimeCode? {
        (try? code(["op": "preview", "value": key]).get()) ?? nil
    }
}

extension CoreBridge: UpdateAPI {
    public func updateCheck(file: String) -> UpdateCheck {
        struct Head: Decodable { let ok: Bool; let kind: String? }
        struct Reply: Decodable { let result: UpdateInfo? }
        let out = Self.take(aetheryte_update_check_json(JSON.encode(["file": file])))
        guard let head = JSON.decode(Head.self, from: out) else { return .failed("format") }
        guard head.ok else { return .failed(head.kind ?? "unknown") }
        guard let reply = JSON.decode(Reply.self, from: out) else { return .failed("format") }
        return reply.result.map(UpdateCheck.found) ?? .latest
    }

    public func updateDownload(
        _ file: UpdateFile, to dest: URL, progress: @escaping @Sendable (UpdateProgress) -> Void
    ) -> CallResult {
        struct Request: Encodable { let file: UpdateFile; let dest: String }
        let out = Self.withSink({ json in
            if let event = JSON.decode(UpdateProgress.self, from: json) { progress(event) }
        }) { callback, context in
            aetheryte_update_download_json(JSON.encode(Request(file: file, dest: dest.path)), callback, context)
        }
        return Self.result(out)
    }
}
