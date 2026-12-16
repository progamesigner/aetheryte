import Foundation
import XCTest

@testable import AetheryteKit

final class FakeCore: CoreAPI, @unchecked Sendable {
    private let lock = NSLock()
    private var _intents: [Intent] = []
    var status = WineStatus(
        host: .supported, runtimeReady: true, prefixReady: true,
        archive: "a.tar.xz", downloadBytes: 1)
    var loginOK = true
    var exitCode: Int32? = 0
    var lastRun: GameRunRequest?
    var pullReply = #"{"ok":true,"result":{"outcome":"up_to_date"}}"#
    var pushReplies = [#"{"ok":true,"result":{"outcome":"pushed","snapshot":"s"}}"#]
    var resolveReply = #"{"ok":true,"result":{"outcome":"pushed","snapshot":"m"}}"#
    var checkReplies = [#"{"ok":true,"result":{"needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0}}"#]
    var installReply = #"{"ok":true}"#
    var patchCalls: [String] = []
    var installGames: [Bool] = []
    var defaultDir: String?
    var syncCalls: [String] = []
    var lastSpec: SyncSpec?
    var lastChoices: [String: SyncSide]?

    var intents: [Intent] { lock.withLock { _intents } }

    func dispatch(_ intent: Intent) -> [CoreEvent] {
        lock.withLock { _intents.append(intent) }
        return []
    }

    func state() -> CoreState { CoreState(state: "awaiting_login", profile: "raider") }

    func login(_ request: LoginRequest) -> LoginResponse {
        let json = loginOK
            ? #"{"ok":true,"session":{"session_id":"SID","remain_seconds":1,"subscription_type":2}}"#
            : #"{"ok":false,"error":"bad otp"}"#
        return JSON.decode(LoginResponse.self, from: json)!
    }

    func wineStatus(_ request: WineRequest) -> CallResult {
        CallResult(ok: true, error: nil, status: status, exitCode: nil)
    }

    func installWine(_ request: WineRequest, progress: @escaping @Sendable (InstallProgress) -> Void) -> CallResult {
        status = WineStatus(host: .supported, runtimeReady: true, prefixReady: true, archive: "a", downloadBytes: 1)
        return CallResult(ok: true, error: nil, status: nil, exitCode: nil)
    }

    func runGame(_ request: GameRunRequest, started: @escaping @Sendable (UInt32) -> Void) -> CallResult {
        lastRun = request
        started(42)
        return CallResult(ok: exitCode != nil, error: exitCode == nil ? "spawn failed" : nil, status: nil, exitCode: exitCode)
    }

    func syncPull(_ spec: SyncSpec) -> SyncResult { sync("pull", spec, pullReply) }

    func syncPush(_ spec: SyncSpec) -> SyncResult {
        sync("push", spec, pushReplies.count > 1 ? pushReplies.removeFirst() : pushReplies[0])
    }

    func syncResolve(_ spec: SyncSpec, choices: [String: SyncSide]) -> SyncResult {
        lastChoices = choices
        return sync("resolve", spec, resolveReply)
    }

    func patchCheck(_ request: PatchRequest) -> PatchCheckResult {
        patchCalls.append("check")
        let reply = checkReplies.count > 1 ? checkReplies.removeFirst() : checkReplies[0]
        return JSON.decode(PatchCheckResult.self, from: reply)!
    }

    func defaultGameDir() -> String? { defaultDir }

    func installPatch(_ request: PatchRequest, progress: @escaping @Sendable (PatchProgress) -> Void) -> CallResult {
        patchCalls.append("install")
        installGames.append(request.installGame)
        progress(JSON.decode(PatchProgress.self, from:
            #"{"stage":"downloading","index":0,"count":1,"name":"D.patch","downloaded":5,"total":10}"#)!)
        return JSON.decode(CallResult.self, from: installReply)!
    }

    private func sync(_ call: String, _ spec: SyncSpec, _ reply: String) -> SyncResult {
        syncCalls.append(call)
        lastSpec = spec
        return JSON.decode(SyncResult.self, from: reply)!
    }
}

private let conflictReply = #"{"ok":true,"result":{"outcome":"conflict","files":[{"path":"FFXIV_CHR01/HOTBAR.DAT","base":"a","local":"b","remote":"c"}]}}"#

extension CallResult {
    init(ok: Bool, error: String?, status: WineStatus?, exitCode: Int32?) {
        var object: [String: Any] = ["ok": ok]
        object["error"] = error
        object["exit_code"] = exitCode
        if let status {
            object["status"] = [
                "host": status.host.rawValue, "runtime_ready": status.runtimeReady,
                "prefix_ready": status.prefixReady, "archive": status.archive,
                "download_bytes": status.downloadBytes,
            ]
        }
        let data = try! JSONSerialization.data(withJSONObject: object)
        self = JSON.decode(CallResult.self, from: String(decoding: data, as: UTF8.self))!
    }
}

/// Keeps settings in memory so test runs leave no preference files behind.
final class MemorySettings: SettingsStore {
    private var values: [String: Any] = [:]
    func string(forKey key: String) -> String? { values[key] as? String }
    func set(_ value: Any?, forKey key: String) { values[key] = value }
}

@MainActor
final class LaunchControllerTests: XCTestCase {
    private var finished = 0
    private var attention: [String] = []

    private func makeController(_ core: FakeCore, gameDir: String, syncDir: String = "") -> LaunchController {
        let defaults = MemorySettings()
        defaults.set(syncDir, forKey: "syncDir")
        let controller = LaunchController(
            core: core, defaults: defaults,
            dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"),
            profilesDir: URL(fileURLWithPath: "/tmp/profiles"))
        controller.gameDir = gameDir
        controller.onFinished = { [unowned self] in finished += 1 }
        controller.onAttention = { [unowned self] in attention.append($0) }
        return controller
    }

    private func waitFor(_ condition: @escaping () -> Bool) async {
        for _ in 0..<200 where !condition() { try? await Task.sleep(nanoseconds: 10_000_000) }
    }

    private func gameDir() throws -> String {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        let game = dir.appendingPathComponent("game")
        try FileManager.default.createDirectory(at: game, withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: game.appendingPathComponent("ffxiv_dx11.exe").path, contents: Data())
        return dir.path
    }

    func testEncodesIntentsAndRequestsInCoreFormat() {
        XCTAssertEqual(
            JSON.encode(Intent.loginSucceeded(sessionId: "S", remainSeconds: 1, subscriptionType: 2)).sortedJSON,
            #"{"remain_seconds":1,"session_id":"S","subscription_type":2,"type":"login_succeeded"}"#
                .sortedJSON)
        let run = GameRunRequest(gameDir: "/g", userPath: nil, sessionId: "S", arch: .x86_64Rosetta, dataDir: "/d")
        let object = try! JSONSerialization.jsonObject(with: Data(JSON.encode(run).utf8)) as! [String: Any]
        XCTAssertEqual(object["data_dir"] as? String, "/d")
        XCTAssertEqual(object["runtime"] as? [String: String], ["kind": "wine_mac", "arch": "x86_64_rosetta"])
    }

    func testRunsGameAndReturnsCoreToAwaitingLogin() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(controller.phase, .ready)

        let result = await controller.submitLogin(LoginRequest(email: "e", password: "p", otp: "123456", recaptchaToken: "t"))
        XCTAssertTrue(result.ok)
        await waitFor { controller.phase == .ready }

        XCTAssertEqual(controller.finishedRuns, 1)
        XCTAssertEqual(finished, 1)
        XCTAssertEqual(core.syncCalls, [], "no sync folder, no sync")
        XCTAssertEqual(core.lastRun?.userPath, "/tmp/profiles/raider/ffxivConfig")
        XCTAssertTrue(core.intents.contains(.gameStarted(pid: 42)))
        XCTAssertTrue(core.intents.contains(.gameExited(exitCode: 0)))
        XCTAssertEqual(Array(core.intents.suffix(3)), [
            .reset, .start(args: ["--profile", "raider"]), .updateChecked(needsPatch: false),
        ])
    }

    func testPatchesBeforeLoginThenPulls() async throws {
        let core = FakeCore()
        core.checkReplies = [
            #"{"ok":true,"result":{"needs_patch":true,"installed":{"game":"2026.11.02.0000.0000"},"patches":[],"total_bytes":10}}"#,
            #"{"ok":true,"result":{"needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0}}"#,
        ]
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(core.patchCalls, ["check", "install", "check"])
        XCTAssertEqual(core.syncCalls, ["pull"])
        XCTAssertEqual(controller.gameVersion, "2026.11.05.0000.0000")
        XCTAssertEqual(Array(core.intents.suffix(2)), [.updateChecked(needsPatch: true), .patchFinished])
    }

    func testOffersToInstallIntoAnEmptyFolderAndInstallsOnlyWhenAsked() async throws {
        let core = FakeCore()
        core.checkReplies = [
            #"{"ok":true,"result":{"state":"empty","needs_patch":true,"installed":{},"patches":[],"total_bytes":100,"installed_bytes":200}}"#,
            #"{"ok":true,"result":{"state":"installed","needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0,"installed_bytes":0}}"#,
        ]
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: [])
        await waitFor { if case .awaitingInstall = controller.phase { true } else { false } }
        XCTAssertEqual(
            controller.phase,
            .awaitingInstall(InstallOffer(resume: false, downloadBytes: 100, installedBytes: 200)))
        XCTAssertFalse(controller.canLogin)
        XCTAssertTrue(controller.canChangeSettings)
        XCTAssertEqual(core.patchCalls, ["check"])
        XCTAssertFalse(core.intents.contains(.updateChecked(needsPatch: true)))

        controller.installGame()
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(core.patchCalls, ["check", "install", "check"])
        XCTAssertEqual(core.installGames, [true])
        XCTAssertEqual(controller.gameVersion, "2026.11.05.0000.0000")
        XCTAssertEqual(Array(core.intents.suffix(2)), [.updateChecked(needsPatch: true), .patchFinished])
    }

    func testSuggestsTheDefaultFolderOnlyWhenNoneIsSaved() {
        let defaults = MemorySettings()
        let core = FakeCore()
        core.defaultDir = "/Users/ada/Library/Application Support/FINAL FANTASY XIV TC"
        let make = {
            LaunchController(
                core: core, defaults: defaults,
                dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"),
                profilesDir: URL(fileURLWithPath: "/tmp/profiles"))
        }
        XCTAssertEqual(make().gameDir, core.defaultDir)
        defaults.set("/Games/FFXIV", forKey: "gameDir")
        XCTAssertEqual(make().gameDir, "/Games/FFXIV")
    }

    func testFailedUpdateBlocksLoginUntilRetrySucceeds() async throws {
        let core = FakeCore()
        core.checkReplies = [
            #"{"ok":false,"error":"patch server unreachable"}"#,
            #"{"ok":true,"result":{"needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0}}"#,
        ]
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertFalse(controller.canLogin)
        XCTAssertEqual(Array(core.intents.suffix(2)), [.reset, .start(args: [])])

        controller.retry()
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(core.patchCalls, ["check", "check"])
        XCTAssertEqual(core.intents.last, .updateChecked(needsPatch: false))
    }

    func testRejectsLoginWithoutGameExecutable() async {
        let core = FakeCore()
        let controller = makeController(core, gameDir: "/nonexistent")
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let result = await controller.submitLogin(LoginRequest(email: "e", password: "p", otp: "1", recaptchaToken: "t"))
        XCTAssertFalse(result.ok)
        XCTAssertEqual(core.lastRun == nil, true)
    }

    func testInstallsMissingRuntimeBeforeLogin() async {
        let core = FakeCore()
        core.status = WineStatus(host: .supported, runtimeReady: false, prefixReady: false, archive: "a", downloadBytes: 1)
        let controller = makeController(core, gameDir: "/nonexistent")
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(controller.phase, .ready)
        XCTAssertEqual(controller.wineStatus?.runtimeReady, true)
    }

    func testBlocksLoginWhenRosettaMissing() async {
        let core = FakeCore()
        core.status = WineStatus(host: .rosettaMissing, runtimeReady: false, prefixReady: false, archive: "a", downloadBytes: 1)
        let controller = makeController(core, gameDir: "/nonexistent")
        controller.start(arguments: [])
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertFalse(controller.canLogin)
    }

    private func login(_ controller: LaunchController) async -> Bool {
        await controller.submitLogin(LoginRequest(email: "e", password: "p", otp: "123456", recaptchaToken: "t")).ok
    }

    func testPullsBeforeLoginAndPushesAfterTheGameThenFinishes() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(core.syncCalls, ["pull"])
        XCTAssertEqual(core.lastSpec, SyncSpec(
            userPath: "/tmp/profiles/raider/ffxivConfig", store: "/sync", profile: "raider",
            stateFile: "/tmp/aetheryte-data/sync/raider.json", machine: "Mac"))

        let loggedIn = await login(controller)
        XCTAssertTrue(loggedIn)
        await waitFor { self.finished == 1 }
        XCTAssertEqual(core.syncCalls, ["pull", "push"])
        XCTAssertTrue(core.intents.contains(.syncFinished))
        XCTAssertEqual(attention, [])
    }

    func testConflictBeforeLoginBlocksLoginUntilResolved() async throws {
        let core = FakeCore()
        core.pullReply = conflictReply
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { if case .conflict(_, afterGame: false) = controller.phase { true } else { false } }
        XCTAssertFalse(controller.canLogin)
        let refused = await login(controller)
        XCTAssertFalse(refused)

        controller.resolve(["FFXIV_CHR01/HOTBAR.DAT": .local])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(core.lastChoices, ["FFXIV_CHR01/HOTBAR.DAT": .local])
        XCTAssertEqual(finished, 0, "resolving before login keeps the launcher open")
    }

    func testConflictAfterTheGameAsksForTheUserThenFinishes() async throws {
        let core = FakeCore()
        core.pushReplies = [conflictReply]
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { controller.phase == .ready }
        _ = await login(controller)
        await waitFor { if case .conflict(_, afterGame: true) = controller.phase { true } else { false } }
        XCTAssertEqual(attention.count, 1)
        XCTAssertEqual(finished, 0)

        controller.resolve(["FFXIV_CHR01/HOTBAR.DAT": .remote])
        await waitFor { self.finished == 1 }
        XCTAssertTrue(core.intents.contains(.syncFinished))
    }

    func testRetryAfterAFailedPushPushesAgain() async throws {
        let core = FakeCore()
        core.pushReplies = [
            #"{"ok":false,"error":"sync folder is offline"}"#,
            #"{"ok":true,"result":{"outcome":"pushed","snapshot":"s"}}"#,
        ]
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { controller.phase == .ready }
        _ = await login(controller)
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertEqual(attention.count, 1)

        controller.retry()
        await waitFor { self.finished == 1 }
        XCTAssertEqual(core.syncCalls, ["pull", "push", "push"])
        XCTAssertEqual(Array(core.intents.drop { $0 != .retry }.prefix(2)), [.retry, .syncFinished])
    }

    func testResolveRequestKeepsFilePathsVerbatim() {
        let spec = SyncSpec(userPath: "/u", store: "/s", profile: "p", stateFile: "/f", machine: "m")
        let json = JSON.resolveRequest(spec, choices: ["FFXIV_CHR01/HOTBAR.DAT": .local])
        let object = try! JSONSerialization.jsonObject(with: Data(json.utf8)) as! [String: Any]
        XCTAssertEqual(object["choices"] as? [String: String], ["FFXIV_CHR01/HOTBAR.DAT": "local"])
        XCTAssertEqual(object["state_file"] as? String, "/f")
        XCTAssertEqual(object["profile"] as? String, "p")
    }
}

private extension String {
    var sortedJSON: String {
        let object = try! JSONSerialization.jsonObject(with: Data(utf8))
        let data = try! JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        return String(decoding: data, as: UTF8.self)
    }
}
