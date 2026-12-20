import CAetheryte
import Foundation

public struct CoreBridgeError: Error, LocalizedError {
    public var errorDescription: String? { "無法初始化 aetheryte_ffi" }
}

/// Thin wrapper over the C ABI; the Rust side serializes access with its own mutex.
public final class CoreBridge: CoreAPI, @unchecked Sendable {
    /// The full version, prerelease included, from the core this app was built with.
    public static let version = String(cString: aetheryte_version())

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
        return JSON.decode(LoginResponse.self, from: out)
            ?? JSON.decode(LoginResponse.self, from: #"{"ok":false,"error":"無法解析登入回應"}"#)!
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

    public func syncResolve(_ spec: SyncSpec, choices: [String: SyncSide]) -> SyncResult {
        Self.syncResult(Self.take(aetheryte_sync_resolve_json(JSON.resolveRequest(spec, choices: choices))))
    }

    public func patchCheck(_ request: PatchRequest) -> PatchCheckResult {
        let out = Self.take(aetheryte_patch_check_json(JSON.encode(request)))
        return JSON.decode(PatchCheckResult.self, from: out)
            ?? JSON.decode(PatchCheckResult.self, from: #"{"ok":false,"error":"無法解析版本檢查回應"}"#)!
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
        JSON.decode(SyncResult.self, from: text)
            ?? JSON.decode(SyncResult.self, from: #"{"ok":false,"error":"無法解析同步回應"}"#)!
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

    fileprivate static func result(_ text: String) -> CallResult {
        JSON.decode(CallResult.self, from: text)
            ?? JSON.decode(CallResult.self, from: #"{"ok":false,"error":"無法解析核心回應"}"#)!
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

    public func password(account: String) -> Result<String?, SecretFailure> {
        secret(["op": "get", "account": account, "kind": "password"])
    }

    public func setPassword(account: String, _ password: String) -> Result<Void, SecretFailure> {
        secret(["op": "set", "account": account, "kind": "password", "value": password]).map { _ in }
    }

    public func deletePassword(account: String) -> Result<Void, SecretFailure> {
        secret(["op": "delete", "account": account, "kind": "password"]).map { _ in }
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

    public func setTotp(account: String, _ key: String) -> Result<Void, SecretFailure> {
        secret(["op": "set", "account": account, "kind": "totp", "value": key]).map { _ in }
    }

    public func deleteTotp(account: String) -> Result<Void, SecretFailure> {
        secret(["op": "delete", "account": account, "kind": "totp"]).map { _ in }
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
