import Combine
import Foundation
import XCTest

@testable import AetheryteKit

final class FakeCore: CoreAPI, @unchecked Sendable {
    private let lock = NSLock()
    private var _intents: [Intent] = []
    var status = WineStatus(
        host: .supported, runtimeReady: true, prefixReady: true,
        archive: "a.tar.xz", downloadBytes: 1)
    /// Answers for one Wine build; `status` covers the rest.
    var statusByArch: [MacArch: WineStatus] = [:]
    var loginOK = true
    var exitCode: Int32? = 0
    /// When set, the fake game keeps running after it starts until the test signals.
    var runGate: DispatchSemaphore?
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
    var lastRevision: String?
    var lastChoices: [String: SyncSide]?

    var intents: [Intent] { lock.withLock { _intents } }

    /// Every core call records itself, then waits here when set: the test holds the whole core.
    var hold: DispatchSemaphore?
    private var _held: [String] = []
    var held: [String] {
        get { lock.withLock { _held } }
        set { lock.withLock { _held = newValue } }
    }

    private func enter(_ call: String) {
        lock.withLock { _held.append(call) }
        hold?.wait()
    }

    func dispatch(_ intent: Intent) -> [CoreEvent] {
        lock.withLock { _intents.append(intent) }
        return []
    }

    /// Like the core: the profile named by the last start's --profile or ?profile=, else none.
    func state() -> CoreState {
        guard case .start(let args)? = intents.last(where: { if case .start = $0 { true } else { false } })
        else { return CoreState(state: "awaiting_login", profile: nil) }
        var profile: String?
        for (index, arg) in args.enumerated() {
            if arg == "--profile", index + 1 < args.count { profile = args[index + 1] }
            if let query = URLComponents(string: arg)?.queryItems?.first(where: { $0.name == "profile" }) {
                profile = query.value
            }
        }
        return CoreState(state: "awaiting_login", profile: profile)
    }

    /// Holds the login on its background thread, to reload the page while signing in.
    var loginDelay: TimeInterval = 0
    /// Holds runGame before the pid arrives, as a game that is still starting.
    var startDelay: TimeInterval = 0

    func login(_ request: LoginRequest) -> LoginResponse {
        enter("login")
        if loginDelay > 0 { Thread.sleep(forTimeInterval: loginDelay) }
        let json = loginOK
            ? #"{"ok":true,"session":{"session_id":"SID","remain_seconds":1,"subscription_type":2}}"#
            : #"{"ok":false,"error":"bad otp"}"#
        return JSON.decode(LoginResponse.self, from: json)!
    }

    func wineStatus(_ request: WineRequest) -> CallResult {
        enter("wineStatus")
        if let status = statusByArch[request.arch] {
            return CallResult(ok: true, error: nil, status: status, exitCode: nil)
        }
        return CallResult(ok: true, error: nil, status: status, exitCode: nil)
    }

    func installWine(_ request: WineRequest, progress: @escaping @Sendable (InstallProgress) -> Void) -> CallResult {
        enter("installWine")
        status = WineStatus(host: .supported, runtimeReady: true, prefixReady: true, archive: "a", downloadBytes: 1)
        return CallResult(ok: true, error: nil, status: nil, exitCode: nil)
    }

    func openWinecfg(_ request: WineRequest) -> CallResult {
        enter("openWinecfg")
        return CallResult(ok: true, error: nil, status: nil, exitCode: nil)
    }

    func rebuildWinePrefix(_ request: WineRequest) -> CallResult {
        enter("rebuildWinePrefix")
        return CallResult(ok: true, error: nil, status: nil, exitCode: nil)
    }

    func runGame(_ request: GameRunRequest, started: @escaping @Sendable (UInt32) -> Void) -> CallResult {
        lastRun = request
        if startDelay > 0 { Thread.sleep(forTimeInterval: startDelay) }
        started(42)
        runGate?.wait()
        return CallResult(ok: exitCode != nil, error: exitCode == nil ? "spawn failed" : nil, status: nil, exitCode: exitCode)
    }

    /// Per sync folder: a pull reply and how long that pull takes.
    var pullReplies: [String: String] = [:]
    var pullDelays: [String: TimeInterval] = [:]
    /// A pull of this folder waits here until the test signals it.
    var pullGates: [String: DispatchSemaphore] = [:]
    private(set) var pullsStarted: [String] = []

    func syncPull(_ spec: SyncSpec) -> SyncResult {
        enter("syncPull")
        syncLock.withLock { pullsStarted.append(spec.store) }
        if let delay = pullDelays[spec.store] { Thread.sleep(forTimeInterval: delay) }
        pullGates[spec.store]?.wait()
        return sync("pull", spec, pullReplies[spec.store] ?? pullReply)
    }

    func syncPush(_ spec: SyncSpec) -> SyncResult {
        enter("syncPush")
        return sync("push", spec, pushReplies.count > 1 ? pushReplies.removeFirst() : pushReplies[0])
    }

    /// Each resolve waits here, when set, until the test signals it.
    var resolveGate: DispatchSemaphore?
    private(set) var resolvesStarted = 0

    func syncResolve(_ spec: SyncSpec, revision: String, choices: [String: SyncSide]) -> SyncResult {
        enter("syncResolve")
        syncLock.withLock { resolvesStarted += 1 }
        resolveGate?.wait()
        lastRevision = revision
        lastChoices = choices
        return sync("resolve", spec, resolveReply)
    }

    /// Each update check waits here, when set, until the test signals it.
    var checkGate: DispatchSemaphore?
    private(set) var checksStarted = 0

    func patchCheck(_ request: PatchRequest) -> PatchCheckResult {
        enter("patchCheck")
        syncLock.withLock { checksStarted += 1 }
        checkGate?.wait()
        syncLock.withLock { patchCalls.append("check") }
        let reply = checkReplies.count > 1 ? checkReplies.removeFirst() : checkReplies[0]
        return JSON.decode(PatchCheckResult.self, from: reply)!
    }

    func defaultGameDir() -> String? { defaultDir }

    func installPatch(_ request: PatchRequest, progress: @escaping @Sendable (PatchProgress) -> Void) -> CallResult {
        enter("installPatch")
        patchCalls.append("install")
        installGames.append(request.installGame)
        progress(JSON.decode(PatchProgress.self, from:
            #"{"stage":"downloading","index":0,"count":1,"name":"D.patch","downloaded":5,"total":10}"#)!)
        return JSON.decode(CallResult.self, from: installReply)!
    }

    var worldsReply = #"{"ok":true,"result":[{"name":"伊弗利特","status":1,"can_create":true},{"name":"鳳凰","status":0,"can_create":false}]}"#
    var newsReply = #"{"ok":false,"error":"parse"}"#

    func worlds(region: String) -> [World]? {
        JSON.decode(FeedResult<[World]>.self, from: worldsReply)?.result
    }

    func news(region: String) -> NewsFeed? {
        JSON.decode(FeedResult<NewsFeed>.self, from: newsReply)?.result
    }

    func regionLinks(region: String) -> RegionLinks? {
        region == "taiwan"
            ? RegionLinks(member: "m", store: "s", upgrade: "u", news: "n") : nil
    }

    private let syncLock = NSLock()
    /// "pull /A", "resolve /B"…: which folder each sync call worked on.
    private(set) var syncLog: [String] = []

    private func sync(_ call: String, _ spec: SyncSpec, _ reply: String) -> SyncResult {
        // A stale pull may still run beside the current one.
        syncLock.withLock {
            syncCalls.append(call)
            syncLog.append("\(call) \(spec.store)")
            lastSpec = spec
        }
        return JSON.decode(SyncResult.self, from: reply)!
    }
}

private let conflictReply = #"{"ok":true,"result":{"outcome":"conflict","revision":"first","files":[{"path":"FFXIV_CHR01/HOTBAR.DAT","base":"a","local":"b","remote":"c","change":{"key":"sync.both_changed"}}]}}"#

/// Keeps settings in memory so test runs leave no preference files behind.
final class MemorySettings: SettingsStore {
    private var values: [String: Any] = [:]
    func object(forKey key: String) -> Any? { values[key] }
    func string(forKey key: String) -> String? { values[key] as? String }
    func set(_ value: Any?, forKey key: String) { values[key] = value }
}

@MainActor
final class LaunchControllerTests: XCTestCase {
    private var finished = 0
    private var attention: [Message] = []

    /// The folders tests expect: the profiles folder they choose, the rest under the data folder.
    static func layout(profiles: URL) -> RegionLayout {
        RegionLayout(
            profiles: profiles,
            defaultUserDir: URL(fileURLWithPath: "/tmp/aetheryte-data/ffxivConfig"),
            syncState: URL(fileURLWithPath: "/tmp/aetheryte-data/sync"))
    }

    private func makeController(
        _ core: FakeCore, gameDir: String, syncDir: String = "", defaults: MemorySettings = MemorySettings(),
        profilesDir: URL = URL(fileURLWithPath: "/tmp/profiles"), appDefaults: MemorySettings? = nil
    ) -> LaunchController {
        defaults.set(syncDir, forKey: "syncDir")
        let controller = LaunchController(
            core: core, defaults: defaults, appDefaults: appDefaults,
            dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"),
            layout: Self.layout(profiles: profilesDir))
        controller.gameDir = gameDir
        // The fake game exits at once; tests of that check set the real minimum themselves.
        controller.minimumGameRun = 0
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
        XCTAssertEqual(
            JSON.encode(run.graphics).sortedJSON,
            #"{"frame_limit":0,"game_mode":true,"hud":false,"left_command_is_ctrl":true,"left_option_is_alt":true,"right_command_is_ctrl":true,"right_option_is_alt":true}"#.sortedJSON)
    }

    func testChangingOtherGraphicsLeavesWineResolutionAloneUntilSelected() throws {
        let settings = MemorySettings()
        let directory = try gameDir()
        let first = makeController(FakeCore(), gameDir: directory, appDefaults: settings)
        XCTAssertNil(first.graphics.resolution)
        first.graphics.frameLimit = 60
        first.graphics.hud = true

        let next = makeController(FakeCore(), gameDir: directory, appDefaults: settings)
        XCTAssertEqual(JSON.encode(next.graphics).sortedJSON, #"{"frame_limit":60,"game_mode":true,"hud":true,"left_command_is_ctrl":true,"left_option_is_alt":true,"right_command_is_ctrl":true,"right_option_is_alt":true}"#.sortedJSON)
        next.graphics.resolution = .standard

        let saved = makeController(FakeCore(), gameDir: directory, appDefaults: settings)
        XCTAssertEqual(
            JSON.encode(saved.graphics).sortedJSON,
            #"{"frame_limit":60,"game_mode":true,"hud":true,"left_command_is_ctrl":true,"left_option_is_alt":true,"resolution":"standard","right_command_is_ctrl":true,"right_option_is_alt":true}"#.sortedJSON)
    }

    func testFrameLimitsDivideTheRefreshRate() {
        XCTAssertEqual(GraphicsSettings.frameLimits(refreshRates: [60], current: 0), [30, 60])
        XCTAssertEqual(GraphicsSettings.frameLimits(refreshRates: [120], current: 0), [30, 40, 60, 120])
        XCTAssertEqual(GraphicsSettings.frameLimits(refreshRates: [60, 144], current: 40), [30, 36, 40, 48, 60, 72, 144])
        XCTAssertEqual(GraphicsSettings.frameLimits(refreshRates: [], current: 0), [])
    }

    func testTheGameGetsTheSavedGraphics() async throws {
        let core = FakeCore()
        let settings = MemorySettings()
        let first = makeController(core, gameDir: try gameDir(), appDefaults: settings)
        XCTAssertEqual(first.graphics, GraphicsSettings())
        XCTAssertTrue(first.graphics.gameMode)
        first.graphics.frameLimit = 60
        first.graphics.resolution = .retina
        first.graphics.hud = true
        first.graphics.gameMode = false
        first.graphics.leftOptionIsAlt = true
        first.graphics.rightOptionIsAlt = false
        first.graphics.leftCommandIsCtrl = false
        first.graphics.rightCommandIsCtrl = true

        let controller = makeController(core, gameDir: try gameDir(), appDefaults: settings)
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        _ = await login(controller)
        await waitFor { self.finished == 1 }
        XCTAssertEqual(core.lastRun?.graphics, first.graphics)

        // Older 0.6.0 settings without gameMode default to Game Mode enabled.
        let legacy = try XCTUnwrap(JSON.decode(GraphicsSettings.self, from: #"{"frameLimit":60,"resolution":"metalfx","hud":true}"#))
        XCTAssertEqual(legacy.frameLimit, 60)
        XCTAssertEqual(legacy.resolution, .metalfx)
        XCTAssertTrue(legacy.hud)
        XCTAssertTrue(legacy.gameMode)
        XCTAssertTrue(legacy.leftOptionIsAlt)
        XCTAssertTrue(legacy.rightOptionIsAlt)
        XCTAssertTrue(legacy.leftCommandIsCtrl)
        XCTAssertTrue(legacy.rightCommandIsCtrl)

        let legacyMappings = try XCTUnwrap(JSON.decode(
            GraphicsSettings.self,
            from: #"{"option_is_alt":true,"command_is_ctrl":true}"#))
        XCTAssertTrue(legacyMappings.leftOptionIsAlt)
        XCTAssertTrue(legacyMappings.rightOptionIsAlt)
        XCTAssertTrue(legacyMappings.leftCommandIsCtrl)
        XCTAssertTrue(legacyMappings.rightCommandIsCtrl)

        let legacyOff = try XCTUnwrap(JSON.decode(
            GraphicsSettings.self,
            from: #"{"option_is_alt":false,"command_is_ctrl":false}"#))
        XCTAssertFalse(legacyOff.leftOptionIsAlt)
        XCTAssertFalse(legacyOff.rightOptionIsAlt)
        XCTAssertFalse(legacyOff.leftCommandIsCtrl)
        XCTAssertFalse(legacyOff.rightCommandIsCtrl)

        let separateMappings = try XCTUnwrap(JSON.decode(
            GraphicsSettings.self,
            from: #"{"left_option_is_alt":true,"right_option_is_alt":false,"left_command_is_ctrl":false,"right_command_is_ctrl":true}"#))
        XCTAssertTrue(separateMappings.leftOptionIsAlt)
        XCTAssertFalse(separateMappings.rightOptionIsAlt)
        XCTAssertFalse(separateMappings.leftCommandIsCtrl)
        XCTAssertTrue(separateMappings.rightCommandIsCtrl)
    }

    func testRunsGameAndReturnsCoreToAwaitingLogin() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(controller.phase, .ready)

        let attempt = beginLogin(controller)
        let result = await controller.submitLogin(credentials, attempt: attempt)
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

    func testAGameThatEndsRightAwayKeepsTheLauncherOpenAndSaysWhy() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.minimumGameRun = 10
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }

        let attempt = beginLogin(controller)
        let result = await controller.submitLogin(credentials, attempt: attempt)
        XCTAssertTrue(result.ok)
        await waitFor { if case .failed = controller.phase { true } else { false } }

        let message = Message.key("login.quick_exit", ["code": "0"])
        XCTAssertEqual(controller.phase, .failed(message))
        XCTAssertEqual(finished, 0, "the launcher must not quit when the game did not run")
        XCTAssertEqual(attention, [message])
        XCTAssertEqual(controller.primaryAction, .retry)
        XCTAssertTrue(controller.primaryEnabled)
        controller.retry()
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(controller.phase, .ready, "retry prepares a new launch")
    }

    func testAnImmediateExitAfterASlowStartKeepsTheLauncherOpen() async throws {
        let core = FakeCore()
        core.startDelay = 0.3
        let controller = makeController(core, gameDir: try gameDir())
        controller.minimumGameRun = 0.15
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }

        let loggedIn = await login(controller)
        XCTAssertTrue(loggedIn)
        await waitFor { controller.finishedRuns == 1 }

        XCTAssertEqual(controller.phase, .failed(.key("login.quick_exit", ["code": "0"])))
        XCTAssertEqual(finished, 0)
    }

    func testAFullRunEndsNormallyWhateverItsExitCode() async throws {
        // The TC client exits with 1 when the player quits normally.
        let core = FakeCore()
        core.exitCode = 1
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }

        let attempt = beginLogin(controller)
        _ = await controller.submitLogin(credentials, attempt: attempt)
        await waitFor { self.finished == 1 }

        XCTAssertEqual(controller.phase, .ready)
        XCTAssertEqual(attention, [], "no failure is shown or notified")
        XCTAssertEqual(core.syncCalls.last, "push", "the settings are pushed")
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

    private func installWithLockedAccount() throws -> (LaunchController, AccountsModel, Account, FakeUnlocker) {
        let core = FakeCore()
        core.checkReplies.insert(
            #"{"ok":true,"result":{"state":"empty","needs_patch":true,"installed":{},"patches":[],"total_bytes":100,"installed_bytes":200}}"#,
            at: 0)
        let controller = makeController(core, gameDir: try gameDir())
        let root = MemorySettings()
        root.set(true, forKey: "unlockBeforeLogin")
        let list = AccountList(root: root, region: RegionSettings(root: root, region: "tw"), code: "tw")
        let target = list.add(name: "", email: "b@example.com")
        list.setSavedPassword(target.id, true)
        list.setSavedTotp(target.id, true)
        list.add(name: "", email: "a@example.com")
        let unlocker = FakeUnlocker()
        let accounts = AccountsModel(
            list: list, secrets: FakeSecrets(), controller: controller, unlocker: unlocker, settings: root)
        return (controller, accounts, target, unlocker)
    }

    func testAccountPickedDuringInstallFillsOnceAndStaysLocked() async throws {
        let (controller, accounts, target, unlocker) = try installWithLockedAccount()
        let bridge = LoginBridge(controller: controller)
        bridge.accounts = accounts
        var sent: [[String: Any]] = []
        bridge.send = { sent.append($0) }
        controller.start(arguments: [])
        await waitFor { if case .awaitingInstall = controller.phase { true } else { false } }
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        accounts.pick(target.id)
        controller.installGame()
        await waitFor { controller.phase == .ready }
        XCTAssertTrue(bridge.isPageReady)
        XCTAssertEqual(sent.compactMap { $0["email"] as? String }, ["a@example.com", "b@example.com"])
        XCTAssertEqual(sent.compactMap { $0["pending"] as? Bool }, [false, true])
        XCTAssertEqual(sent.compactMap { $0["password"] as? String }, [""])
        XCTAssertEqual(sent.compactMap { $0["otp"] as? String }, [""])
        XCTAssertEqual(unlocker.asked, 0)
    }

    func testPasswordOnlyAccountFillsWhenPageReadiesBeforeLaunchReady() async throws {
        let core = FakeCore()
        core.checkReplies.insert(
            #"{"ok":true,"result":{"state":"empty","needs_patch":true,"installed":{},"patches":[],"total_bytes":100,"installed_bytes":200}}"#,
            at: 0)
        let controller = makeController(core, gameDir: try gameDir())
        let root = MemorySettings()
        root.set(true, forKey: "unlockBeforeLogin")
        let list = AccountList(root: root, region: RegionSettings(root: root, region: "tw"), code: "tw")
        let account = list.add(name: "", email: "pwonly@example.com")
        list.setSavedPassword(account.id, true)
        let secrets = FakeSecrets()
        _ = secrets.write("hunter2", as: .password, of: account.id)
        let unlocker = FakeUnlocker()
        let accounts = AccountsModel(
            list: list, secrets: secrets, controller: controller, unlocker: unlocker, settings: root)
        let bridge = LoginBridge(controller: controller)
        bridge.accounts = accounts
        var sent: [[String: Any]] = []
        bridge.send = { sent.append($0) }
        controller.start(arguments: [])
        await waitFor { if case .awaitingInstall = controller.phase { true } else { false } }
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        XCTAssertFalse(sent.contains { $0["password"] as? String == "hunter2" })
        controller.installGame()
        await waitFor { controller.phase == .ready }
        await waitFor { sent.contains { $0["password"] as? String == "hunter2" } }
        XCTAssertTrue(sent.contains { $0["password"] as? String == "hunter2" })
        XCTAssertEqual(unlocker.asked, 0)
    }

    func testRemovingThePendingPickDuringInstallOpensTheSamePage() async throws {
        let (controller, accounts, target, unlocker) = try installWithLockedAccount()
        let other = try XCTUnwrap(accounts.list.selectedID)
        let bridge = LoginBridge(controller: controller)
        bridge.accounts = accounts
        var sent: [[String: Any]] = []
        bridge.send = { sent.append($0) }
        controller.start(arguments: [])
        await waitFor { if case .awaitingInstall = controller.phase { true } else { false } }
        accounts.pick(target.id)
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        XCTAssertEqual(sent.compactMap { $0["pending"] as? Bool }, [true])
        sent.removeAll()
        await accounts.remove(other)
        XCTAssertTrue(sent.isEmpty)
        await accounts.remove(target.id)
        controller.installGame()
        await waitFor { controller.phase == .ready }
        XCTAssertTrue(bridge.isPageReady)
        XCTAssertNil(accounts.list.selected)
        XCTAssertNil(accounts.launchUnlock)
        XCTAssertEqual(unlocker.asked, 0)
        XCTAssertEqual(sent.compactMap { $0["pending"] as? Bool }, [false])
        XCTAssertEqual(sent.compactMap { $0["password"] as? String }, [""])
        XCTAssertEqual(sent.compactMap { $0["otp"] as? String }, [""])
        XCTAssertTrue(sent.contains { $0["otpExpiresAt"] is NSNull })
        XCTAssertFalse(sent.contains { $0["email"] != nil })
    }

    func testSuggestsTheDefaultFolderOnlyWhenNoneIsSaved() {
        let defaults = MemorySettings()
        let core = FakeCore()
        core.defaultDir = "/Users/ada/Library/Application Support/FINAL FANTASY XIV TC"
        let make = {
            LaunchController(
                core: core, defaults: defaults,
                dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"),
                layout: Self.layout(profiles: URL(fileURLWithPath: "/tmp/profiles")))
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
        let attempt = beginLogin(controller)
        let result = await controller.submitLogin(credentials, attempt: attempt)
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

    /// A Mac on macOS 27 without Rosetta: only ARM64EC runs there.
    private func coreWithoutRosetta() -> FakeCore {
        let core = FakeCore()
        for (arch, host) in [(MacArch.x86_64Rosetta, HostSupport.rosettaMissing), (.arm64Fex, .supported)] {
            core.statusByArch[arch] = WineStatus(
                host: host, recommended: .arm64Fex, runtimeReady: true, prefixReady: true, archive: "a",
                downloadBytes: 1)
        }
        return core
    }

    func testUsesTheRecommendedWineUntilThePlayerPicksOne() async {
        let settings = MemorySettings()
        let controller = makeController(coreWithoutRosetta(), gameDir: "/nonexistent", defaults: settings)
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(controller.phase, .ready)
        XCTAssertEqual(controller.arch, .arm64Fex)
        XCTAssertEqual(settings.string(forKey: "wineArch"), MacArch.arm64Fex.rawValue)
    }

    func testKeepsTheWineThePlayerPicked() async {
        let settings = MemorySettings()
        settings.set(MacArch.x86_64Rosetta.rawValue, forKey: "wineArch")
        let controller = makeController(coreWithoutRosetta(), gameDir: "/nonexistent", defaults: settings)
        controller.start(arguments: [])
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertEqual(controller.phase, .failed(.key("runtime.rosetta")))
        XCTAssertEqual(controller.arch, .x86_64Rosetta)
    }

    func testBlocksLoginWhenRosettaMissing() async {
        let core = FakeCore()
        core.status = WineStatus(host: .rosettaMissing, runtimeReady: false, prefixReady: false, archive: "a", downloadBytes: 1)
        let controller = makeController(core, gameDir: "/nonexistent")
        controller.start(arguments: [])
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertFalse(controller.canLogin)
    }

    /// Launch pressed on a loaded page, then the page reports that reCAPTCHA started.
    @discardableResult
    private func beginLogin(_ controller: LaunchController) -> Int {
        controller.pageReady(recaptchaLoaded: true)
        // 0 is never handed out: when Launch is refused, later answers are rejected as stale.
        let attempt = controller.requestLogin() ?? 0
        controller.loginVerifying(attempt: attempt)
        return attempt
    }

    private let credentials = LoginRequest(email: "e", password: "p", otp: "123456", recaptchaToken: "t")

    private func login(_ controller: LaunchController) async -> Bool {
        let attempt = beginLogin(controller)
        return await controller.submitLogin(credentials, attempt: attempt).ok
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

        controller.resolve(["FFXIV_CHR01/HOTBAR.DAT": .local], revision: "first")
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(core.lastChoices, ["FFXIV_CHR01/HOTBAR.DAT": .local])
        XCTAssertEqual(finished, 0, "resolving before login keeps the launcher open")
    }

    func testARefreshedConflictRejectsThePreviousRevision() async throws {
        let core = FakeCore()
        core.pullReply = conflictReply
        core.resolveReply = conflictReply.replacingOccurrences(of: "first", with: "second")
            .replacingOccurrences(of: #""local":"b""#, with: #""local":null"#)
            .replacingOccurrences(of: "sync.both_changed", with: "sync.here_deleted")
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: [])
        await waitFor { if case .conflict = controller.phase { true } else { false } }
        guard case .conflict(let first, _) = controller.phase else { return XCTFail() }
        XCTAssertEqual(first.files.first?.change, .key("sync.both_changed"))
        let choices: [String: SyncSide] = ["FFXIV_CHR01/HOTBAR.DAT": .remote]
        controller.resolve(choices, revision: "first")
        await waitFor { if case .conflict(let c, _) = controller.phase { c.revision == "second" } else { false } }
        guard case .conflict(let second, _) = controller.phase,
              let file = second.files.first else { return XCTFail() }
        XCTAssertTrue(file.localChanged && file.remoteChanged)
        XCTAssertEqual(file.change, .key("sync.here_deleted"))
        XCTAssertEqual(core.lastRevision, "first")
        controller.resolve(choices, revision: "first")
        XCTAssertEqual(core.resolvesStarted, 1)
        core.resolveReply = #"{"ok":true,"result":{"outcome":"pushed"}}"#
        controller.resolve(choices, revision: "second")
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(core.lastRevision, "second")
    }

    func testResolveIsRefusedWhileANewFolderIsPulled() async throws {
        let core = FakeCore()
        core.pullReply = conflictReply
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { if case .conflict(_, afterGame: false) = controller.phase { true } else { false } }

        core.pullDelays = ["/B": 0.2]
        controller.syncDir = "/B"
        controller.resolve(["FFXIV_CHR01/HOTBAR.DAT": .local], revision: "first")
        await waitFor { core.syncCalls.count == 2 }
        try await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertNil(core.lastChoices, "the old folder's choices must not be applied to /B")
        XCTAssertEqual(core.syncCalls, ["pull", "pull"])
    }

    func testADeepLinkDuringTheUpdateCheckDoesNotStartASecondPreparation() async throws {
        let core = FakeCore()
        let gate = DispatchSemaphore(value: 0)
        core.checkGate = gate
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/A")
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { core.checksStarted == 1 }
        XCTAssertEqual(controller.phase, .checkingUpdate)

        controller.start(arguments: ["aetheryte://launch"])
        try await Task.sleep(nanoseconds: 100_000_000)
        gate.signal()
        gate.signal()
        await waitFor { controller.phase == .ready }
        try await Task.sleep(nanoseconds: 150_000_000)
        XCTAssertEqual(core.checksStarted, 1, "the deep link is refused while preparing")
        XCTAssertEqual(core.syncLog, ["pull /A"], "exactly one pull")
        XCTAssertEqual(controller.phase, .ready)
    }

    // MARK: One flow at a time

    /// Every public entry point that starts core work.
    enum Entry: String, CaseIterable {
        case start, deepLink, installGame, retry, resolve, gameDir, arch, syncDir, profile, defaultUserDir
    }

    /// A controller resting where `entry` is valid (`start`: not started yet).
    private func rest(for entry: Entry, _ core: FakeCore) async throws -> LaunchController {
        switch entry {
        case .installGame:
            core.checkReplies = [
                #"{"ok":true,"result":{"state":"empty","needs_patch":true,"installed":{},"patches":[],"total_bytes":100,"installed_bytes":0}}"#,
            ]
        case .retry: core.pullReply = #"{"ok":false,"error":"store offline"}"#
        case .resolve: core.pullReply = conflictReply
        default: break
        }
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/A")
        guard entry != .start else { return controller }
        controller.start(arguments: ["--profile", "raider"])
        await waitFor {
            switch (entry, controller.phase) {
            case (.installGame, .awaitingInstall), (.retry, .failed), (.resolve, .conflict(_, afterGame: false)),
                 (.deepLink, .ready), (.gameDir, .ready), (.arch, .ready), (.syncDir, .ready),
                 (.profile, .ready), (.defaultUserDir, .ready):
                true
            default: false
            }
        }
        return controller
    }

    private func enter(_ entry: Entry, _ controller: LaunchController) {
        switch entry {
        case .start: controller.start(arguments: ["--profile", "raider"])
        case .deepLink: controller.start(arguments: ["aetheryte://launch"])
        case .installGame: controller.installGame()
        case .retry: controller.retry()
        case .resolve: controller.resolve(["FFXIV_CHR01/HOTBAR.DAT": .local], revision: "first")
        case .gameDir: controller.gameDir += "-other"
        case .arch: controller.arch = controller.arch == .x86_64Rosetta ? .arm64Fex : .x86_64Rosetta
        case .syncDir: controller.syncDir += "-other"
        case .profile: controller.selectedProfile += "-other"
        case .defaultUserDir: controller.defaultUserDir += "-other"
        }
    }

    func testEveryEntryPointStartsAtMostOneFlowPerTurn() async throws {
        for first in Entry.allCases {
            for second in Entry.allCases {
                let core = FakeCore()
                let controller = try await rest(for: first, core)
                let hold = DispatchSemaphore(value: 0)
                core.held = []
                core.hold = hold

                enter(first, controller)
                enter(second, controller)
                try await Task.sleep(nanoseconds: 60_000_000)
                XCTAssertEqual(core.held.count, 1, "\(first) then \(second): \(core.held)")

                core.hold = nil
                for _ in 0..<4 { hold.signal() }
            }
        }
    }

    // MARK: One rule for sync-folder changes before login

    enum PreLaunchSyncState: CaseIterable {
        case ready, pulling, conflict, pullFailed, resolving, resolveFailed
    }

    /// A controller on folder /A in `state`, and the gate holding its sync call, if one is held.
    private func reach(
        _ state: PreLaunchSyncState, _ core: FakeCore, arguments: [String] = ["--profile", "raider"]
    ) async throws -> (LaunchController, DispatchSemaphore?) {
        let failed = #"{"ok":false,"error":"store offline"}"#
        var gate: DispatchSemaphore?
        switch state {
        case .ready: break
        case .pulling:
            gate = DispatchSemaphore(value: 0)
            core.pullGates = ["/A": gate!]
        case .pullFailed: core.pullReplies = ["/A": failed]
        case .conflict, .resolving, .resolveFailed: core.pullReplies = ["/A": conflictReply]
        }
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/A")
        controller.start(arguments: arguments)
        switch state {
        case .ready: await waitFor { controller.phase == .ready }
        case .pulling: await waitFor { core.pullsStarted.contains("/A") }
        case .pullFailed: await waitFor { if case .failed = controller.phase { true } else { false } }
        case .conflict, .resolving, .resolveFailed:
            await waitFor { if case .conflict(_, afterGame: false) = controller.phase { true } else { false } }
        }
        if state == .resolving {
            gate = DispatchSemaphore(value: 0)
            core.resolveGate = gate
        }
        if state == .resolveFailed { core.resolveReply = failed }
        if state == .resolving || state == .resolveFailed {
            controller.resolve(["FFXIV_CHR01/HOTBAR.DAT": .local], revision: "first")
        }
        if state == .resolving { await waitFor { core.resolvesStarted == 1 } }
        if state == .resolveFailed {
            await waitFor { if case .failed = controller.phase { true } else { false } }
        }
        return (controller, gate)
    }

    /// States where no core sync call runs: a folder change is taken.
    private let settledStates: [PreLaunchSyncState] = [.ready, .conflict, .pullFailed, .resolveFailed]

    func testANewSyncFolderPullsAfreshFromEveryPreLaunchState() async throws {
        for state in settledStates {
            let core = FakeCore()
            let (controller, gate) = try await reach(state, core)
            XCTAssertNil(gate)
            let resolvesBefore = core.syncLog.filter { $0.hasPrefix("resolve") }.count

            controller.syncDir = "/B"
            XCTAssertEqual(controller.phase, .syncing, "\(state): enters syncing at once")
            XCTAssertFalse(controller.canChangeSettings)
            await waitFor { core.syncLog.contains("pull /B") && controller.phase == .ready }
            try await Task.sleep(nanoseconds: 100_000_000)
            XCTAssertEqual(controller.phase, .ready, "\(state): ends on /B's pull, not /A's late result")
            XCTAssertTrue(core.syncLog.contains("pull /B"), "\(state): pulls the new folder")
            XCTAssertFalse(core.syncLog.contains { $0.hasSuffix("/B") && !$0.hasPrefix("pull") },
                           "\(state): nothing computed for /A is applied to /B")
            XCTAssertEqual(core.syncLog.filter { $0.hasPrefix("resolve") }.count, resolvesBefore,
                           "\(state): no resolve starts after the change")
            XCTAssertEqual(controller.primaryAction, .launch, "\(state): no retry of /A is left")
        }
    }

    func testTurningSyncOffFromEveryPreLaunchStateContinues() async throws {
        for state in settledStates {
            let core = FakeCore()
            let (controller, _) = try await reach(state, core)
            let callsBefore = core.syncCalls.count

            controller.syncDir = ""
            XCTAssertEqual(controller.phase, .ready, "\(state): sync off goes straight to Ready")
            try await Task.sleep(nanoseconds: 100_000_000)
            XCTAssertEqual(controller.phase, .ready, "\(state)")
            XCTAssertEqual(core.syncCalls.count, callsBefore, "\(state): no new sync call")
            XCTAssertEqual(controller.primaryAction, .launch, "\(state): no retry of /A is left")
        }
    }

    func testAFolderChangeIsRefusedWhileACoreSyncCallRuns() async throws {
        for state in [PreLaunchSyncState.pulling, .resolving] {
            for change in ["/B", ""] {
                let core = FakeCore()
                let (controller, gate) = try await reach(state, core)
                let gateHeld = try XCTUnwrap(gate)

                controller.syncDir = change
                XCTAssertEqual(controller.syncDir, "/A", "\(state) -> '\(change)': refused")
                XCTAssertEqual(controller.phase, .syncing, "\(state) -> '\(change)': Launch stays closed")
                XCTAssertFalse(controller.canChangeSettings)
                XCTAssertFalse(core.pullsStarted.contains("/B"))

                gateHeld.signal()
                await waitFor { controller.phase == .ready }
                XCTAssertEqual(controller.phase, .ready, "\(state): opens once /A's call returned")
                XCTAssertFalse(core.syncLog.contains { $0.hasSuffix("/B") }, "\(state): /B never touched")
                XCTAssertEqual(controller.syncDir, "/A")
            }
        }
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

        controller.resolve(["FFXIV_CHR01/HOTBAR.DAT": .remote], revision: "first")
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

    func testAFailedPushLocksSettingsUntilRetryPushesIt() async throws {
        let core = FakeCore()
        core.pushReplies = [
            #"{"ok":false,"error":"sync folder is offline"}"#,
            #"{"ok":true,"result":{"outcome":"pushed","snapshot":"s"}}"#,
        ]
        let dir = try gameDir()
        let controller = makeController(core, gameDir: dir, syncDir: "/A")
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { controller.phase == .ready }
        _ = await login(controller)
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertFalse(controller.canChangeSettings, "the game's settings still wait for their push")

        let resets = core.intents.filter { $0 == .reset }.count
        controller.start(arguments: ["--profile", "raider"])
        controller.start(arguments: ["aetheryte://launch"])
        controller.syncDir = "/B"
        controller.gameDir = dir + "-other"
        controller.arch = .arm64Fex
        XCTAssertEqual(core.intents.filter { $0 == .reset }.count, resets, "nothing rearms the core")
        XCTAssertEqual(controller.syncDir, "/A")
        XCTAssertEqual(controller.gameDir, dir)
        XCTAssertEqual(controller.arch, .x86_64Rosetta)
        guard case .failed = controller.phase else { return XCTFail("still failed: \(controller.phase)") }

        controller.retry()
        await waitFor { self.finished == 1 }
        XCTAssertEqual(core.syncLog, ["pull /A", "push /A", "push /A"], "Retry pushes to the folder of the game")
    }

    func testTheGameSessionLastsUntilTheGameExitedAndItsSettingsArePushed() async throws {
        let core = FakeCore()
        let gate = DispatchSemaphore(value: 0)
        core.runGate = gate
        core.pushReplies = [
            #"{"ok":false,"error":"sync folder is offline"}"#,
            #"{"ok":true,"result":{"outcome":"pushed","snapshot":"s"}}"#,
        ]
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        let published = Recorder<Bool>()
        let watch = controller.$gameSessionActive.removeDuplicates().sink { published.values.append($0) }
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        XCTAssertFalse(controller.gameSessionActive)

        let attempt = beginLogin(controller)
        _ = await controller.submitLogin(credentials, attempt: attempt)
        XCTAssertTrue(controller.gameSessionActive, "from the moment the game is being started")
        await waitFor { controller.phase == .gameRunning(pid: 42) }
        XCTAssertTrue(controller.gameSessionActive)
        gate.signal()
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertTrue(controller.gameSessionActive, "the push is still pending")

        controller.retry()
        await waitFor { self.finished == 1 }
        XCTAssertFalse(controller.gameSessionActive)
        XCTAssertEqual(published.values, [false, true, false], "the menu bar menu redraws from it")
        watch.cancel()
    }

    func testTheVersionLineHidesWhileTheGameRunsAndItsSettingsArePushed() async throws {
        let core = FakeCore()
        let gate = DispatchSemaphore(value: 0)
        core.runGate = gate
        core.pushReplies = [
            #"{"ok":false,"error":"sync folder is offline"}"#,
            #"{"ok":true,"result":{"outcome":"pushed","snapshot":"s"}}"#,
        ]
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        XCTAssertTrue(controller.showsVersionLine, "ready")

        let attempt = beginLogin(controller)
        _ = await controller.submitLogin(credentials, attempt: attempt)
        XCTAssertTrue(controller.showsVersionLine, "正在啟動遊戲… stays on the version line")
        await waitFor { controller.phase == .gameRunning(pid: 42) }
        XCTAssertFalse(controller.showsVersionLine, "遊戲執行中")
        gate.signal()
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertFalse(controller.showsVersionLine, "the push failed and waits for 重試")

        controller.retry()
        await waitFor { !controller.gameSessionActive }
        XCTAssertTrue(controller.showsVersionLine, "the session is over")
    }

    func testAGameThatFailsToStartEndsTheGameSession() async throws {
        let core = FakeCore()
        core.exitCode = nil
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        _ = await login(controller)
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertFalse(controller.gameSessionActive, "nothing runs and nothing waits for a push")
    }

    func testTheMenuBarMenuShowsTheSessionLineAndOneShowHideToggle() {
        XCTAssertEqual(
            StatusMenuModel(gameSession: false, syncing: false, windowShown: true),
            StatusMenuModel(status: nil, toggle: "隱藏 Aetheryte"))
        XCTAssertEqual(
            StatusMenuModel(gameSession: false, syncing: false, windowShown: false),
            StatusMenuModel(status: nil, toggle: "顯示 Aetheryte"))
        XCTAssertEqual(
            StatusMenuModel(gameSession: true, syncing: false, windowShown: false),
            StatusMenuModel(status: "遊戲執行中", toggle: "顯示 Aetheryte"))
        XCTAssertEqual(
            StatusMenuModel(gameSession: true, syncing: true, windowShown: true),
            StatusMenuModel(status: "正在同步角色設定…", toggle: "隱藏 Aetheryte"))
        XCTAssertEqual(
            StatusMenuModel(gameSession: false, syncing: true, windowShown: true).status, nil,
            "a pull before login is no game session")
    }

    func testResolveRequestKeepsFilePathsVerbatim() {
        let spec = SyncSpec(userPath: "/u", store: "/s", profile: "p", stateFile: "/f", machine: "m")
        let json = JSON.resolveRequest(spec, revision: "first", choices: ["FFXIV_CHR01/HOTBAR.DAT": .local])
        let object = try! JSONSerialization.jsonObject(with: Data(json.utf8)) as! [String: Any]
        XCTAssertEqual(object["revision"] as? String, "first")
        XCTAssertEqual(object["choices"] as? [String: String], ["FFXIV_CHR01/HOTBAR.DAT": "local"])
        XCTAssertEqual(object["state_file"] as? String, "/f")
        XCTAssertEqual(object["profile"] as? String, "p")
    }

    func testLaunchEnablesOnceThePageIsReadySoAPressAlwaysAnswers() async throws {
        let controller = makeController(FakeCore(), gameDir: try gameDir())
        XCTAssertEqual(controller.primaryAction, .preparing)
        XCTAssertFalse(controller.primaryEnabled)
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(controller.primaryAction, .launch)
        XCTAssertFalse(controller.primaryEnabled, "page not ready yet")
        XCTAssertEqual(controller.launchProgress, "正在載入安全驗證…", "the wait says why")

        controller.pageReady(recaptchaLoaded: true)
        XCTAssertTrue(controller.primaryEnabled, "an invalid form still presses: the page marks the bad fields")
        XCTAssertNil(controller.launchProgress)
        XCTAssertNotNil(controller.requestLogin(), "the press reaches the page")
        XCTAssertFalse(controller.fieldsLocked)

        controller.pageReady(recaptchaLoaded: false)
        XCTAssertFalse(controller.primaryEnabled, "the reCAPTCHA notice says why")
    }

    func testLaunchProgressTakesTheVersionLineAndTheButtonKeepsItsLabel() async throws {
        let core = FakeCore()
        core.loginDelay = 0.3
        core.startDelay = 0.3
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        controller.pageReady(recaptchaLoaded: true)
        XCTAssertNil(controller.launchProgress)

        let attempt = try XCTUnwrap(controller.requestLogin())
        XCTAssertEqual(controller.launchProgress, "安全驗證…")
        XCTAssertFalse(controller.primaryEnabled)
        controller.loginVerifying(attempt: attempt)
        XCTAssertEqual(controller.launchProgress, "安全驗證…")

        let login = Task { await controller.submitLogin(credentials, attempt: attempt) }
        await waitFor { controller.loginStage == .signingIn }
        XCTAssertEqual(controller.launchProgress, "登入伺服器…")
        XCTAssertFalse(controller.primaryEnabled)
        _ = await login.value
        XCTAssertEqual(controller.phase, .gameRunning(pid: nil))
        XCTAssertEqual(controller.launchProgress, "正在啟動遊戲…")
        XCTAssertEqual(controller.primaryAction, .loggingIn, "no 隱藏啟動器 before the game process exists")
        XCTAssertFalse(controller.primaryEnabled)
        XCTAssertTrue(controller.loginBusy)
        await waitFor { core.intents.contains(.gameStarted(pid: 42)) }
    }

    func testTheLauncherHidesOnlyOnceTheGameProcessExists() async throws {
        let core = FakeCore()
        core.startDelay = 0.3
        let gate = DispatchSemaphore(value: 0)
        core.runGate = gate
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        XCTAssertFalse(controller.gameProcessStarted)

        let attempt = beginLogin(controller)
        _ = await controller.submitLogin(credentials, attempt: attempt)
        XCTAssertEqual(controller.phase, .gameRunning(pid: nil))
        XCTAssertFalse(controller.gameProcessStarted, "hiding now quits the app before Wine is spawned")

        await waitFor { controller.phase == .gameRunning(pid: 42) }
        XCTAssertTrue(controller.gameProcessStarted)
        XCTAssertEqual(controller.primaryAction, .hideLauncher)
        XCTAssertNil(controller.launchProgress)
        gate.signal()
        await waitFor { controller.phase == .ready }
        XCTAssertFalse(controller.gameProcessStarted)
    }

    func testTheGameSettingsFolderIsTheProfileOrTheDefaultFolder() throws {
        let defaults = MemorySettings()
        let controller = makeController(FakeCore(), gameDir: "/nonexistent", defaults: defaults)
        XCTAssertNil(controller.profile)
        XCTAssertEqual(controller.gameSettingsFolder.path, "/tmp/aetheryte-data/ffxivConfig")
        XCTAssertEqual(controller.defaultUserFolder.path, "/tmp/aetheryte-data/ffxivConfig")

        controller.defaultUserDir = "/Volumes/Data/ffxiv"
        XCTAssertEqual(defaults.string(forKey: "defaultUserDir"), "/Volumes/Data/ffxiv")
        XCTAssertEqual(controller.gameSettingsFolder.path, "/Volumes/Data/ffxiv")
        controller.defaultUserDir = ""
        XCTAssertEqual(controller.gameSettingsFolder.path, "/tmp/aetheryte-data/ffxivConfig", "empty is the default")

        controller.selectedProfile = "alt"
        XCTAssertEqual(defaults.string(forKey: "profile"), "alt")
        XCTAssertEqual(controller.profile, "alt")
        XCTAssertEqual(controller.gameSettingsFolder.path, "/tmp/profiles/alt/ffxivConfig")
    }

    func testALinkProfileOverridesTheSavedOneForThatRunOnly() async throws {
        let defaults = MemorySettings()
        defaults.set("alt", forKey: "profile")
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir(), defaults: defaults)
        controller.start(arguments: ["aetheryte://launch?profile=raider"])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(controller.profile, "raider")
        XCTAssertEqual(controller.linkProfile, "raider")
        XCTAssertEqual(controller.selectedProfile, "alt", "the saved choice is kept")
        XCTAssertEqual(controller.gameSettingsFolder.path, "/tmp/profiles/raider/ffxivConfig")
        XCTAssertEqual(defaults.string(forKey: "profile"), "alt")

        controller.start(arguments: ["aetheryte://launch"])
        await waitFor { controller.phase == .ready }
        XCTAssertNil(controller.linkProfile)
        XCTAssertEqual(controller.profile, "alt")
    }

    func testALinkNamingDefaultMeansTheDefaultFolder() async throws {
        let defaults = MemorySettings()
        defaults.set("alt", forKey: "profile")
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync", defaults: defaults)
        controller.start(arguments: ["--profile", "Default"])
        await waitFor { controller.phase == .ready }
        XCTAssertNil(controller.profile, "the link picks 預設 over the saved profile")
        XCTAssertEqual(controller.linkProfile, "", "set by the link, as 預設")
        XCTAssertEqual(controller.selectedProfile, "alt")
        XCTAssertEqual(controller.gameSettingsFolder.path, "/tmp/aetheryte-data/ffxivConfig")
        XCTAssertEqual(core.lastSpec?.profile, "default")
        XCTAssertEqual(core.lastSpec?.userPath, "/tmp/aetheryte-data/ffxivConfig")
    }

    func testTheGameAlwaysRunsWithAUserFolder() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let loggedIn = await login(controller)
        XCTAssertTrue(loggedIn)
        await waitFor { self.finished == 1 }
        XCTAssertEqual(core.lastRun?.userPath, "/tmp/aetheryte-data/ffxivConfig", "never the prefix's My Games")
    }

    func testTheDefaultSyncsUnderTheProfileKeyDefault() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(core.syncCalls, ["pull"])
        XCTAssertEqual(core.lastSpec, SyncSpec(
            userPath: "/tmp/aetheryte-data/ffxivConfig", store: "/sync", profile: "default",
            stateFile: "/tmp/aetheryte-data/sync/default.json", machine: "Mac"))
    }

    private func profilesFolder(_ names: [String]) throws -> URL {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        for name in names {
            try FileManager.default.createDirectory(
                at: dir.appendingPathComponent(name), withIntermediateDirectories: true)
        }
        FileManager.default.createFile(atPath: dir.appendingPathComponent("notes.txt").path, contents: Data())
        return dir
    }

    func testListsProfileFoldersSortedWithoutTheReservedDefault() throws {
        let dir = try profilesFolder(["raider", "Alt", "default", "crafter"])
        let controller = makeController(FakeCore(), gameDir: "/nonexistent", profilesDir: dir)
        XCTAssertEqual(controller.profiles(), ["Alt", "crafter", "raider"])
        let empty = makeController(
            FakeCore(), gameDir: "/nonexistent",
            profilesDir: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
        XCTAssertEqual(empty.profiles(), [], "no profiles folder yet")
    }

    func testCreatingAProfileMakesItsFolderAndSelectsIt() throws {
        let dir = try profilesFolder(["raider"])
        let defaults = MemorySettings()
        let controller = makeController(FakeCore(), gameDir: "/nonexistent", defaults: defaults, profilesDir: dir)
        XCTAssertEqual(controller.createProfile("主角"), .key("profile.name_bad"))
        XCTAssertEqual(controller.createProfile("a b"), .key("profile.name_bad"))
        XCTAssertEqual(controller.createProfile(String(repeating: "a", count: 33)), .key("profile.name_bad"))
        XCTAssertEqual(controller.createProfile("Raider"), .key("profile.name_taken"))
        XCTAssertEqual(controller.createProfile("default"), .key("profile.name_reserved"))
        XCTAssertEqual(controller.createProfile("Default"), .key("profile.name_reserved"))
        XCTAssertEqual(controller.profiles(), ["raider"], "nothing created for a refused name")

        let name = "main-2_b" + String(repeating: "x", count: 24)
        XCTAssertNil(controller.createProfile(name))
        var isDir: ObjCBool = false
        XCTAssertTrue(FileManager.default.fileExists(
            atPath: dir.appendingPathComponent("\(name)/ffxivConfig").path, isDirectory: &isDir))
        XCTAssertTrue(isDir.boolValue)
        XCTAssertEqual(controller.selectedProfile, name)
        XCTAssertEqual(defaults.string(forKey: "profile"), name)
    }

    /// Profiles with a settings file each, and a sync record for every name in `records`.
    private func managedProfiles(_ names: [String], records: [String]) throws -> RegionLayout {
        let dir = try profilesFolder(names.map { "profiles/\($0)/ffxivConfig" } + ["sync"])
        for name in names {
            try Data(name.utf8).write(to: dir.appendingPathComponent("profiles/\(name)/ffxivConfig/FFXIV.cfg"))
        }
        for name in records { try Data("{}".utf8).write(to: dir.appendingPathComponent("sync/\(name).json")) }
        return RegionLayout(
            profiles: dir.appendingPathComponent("profiles"), defaultUserDir: dir.appendingPathComponent("default"),
            syncState: dir.appendingPathComponent("sync"))
    }

    private func names(in dir: URL) throws -> [String] {
        try FileManager.default.contentsOfDirectory(atPath: dir.path).sorted()
    }

    func testRenamingAProfileMovesItsFilesForgetsBothSyncRecordsAndKeepsItSelected() throws {
        let layout = try managedProfiles(["alt", "main"], records: ["alt", "main", "raider"])
        let defaults = MemorySettings()
        defaults.set("main", forKey: "profile")
        let controller = LaunchController(
            core: FakeCore(), defaults: defaults, dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"), layout: layout)
        XCTAssertEqual(controller.renameProfile("main", to: "ALT"), .key("profile.name_taken"))
        XCTAssertEqual(controller.renameProfile("main", to: "Default"), .key("profile.name_reserved"))
        XCTAssertEqual(try names(in: layout.syncState), ["alt.json", "main.json", "raider.json"])

        XCTAssertNil(controller.renameProfile("main", to: "raider"))
        XCTAssertEqual(controller.profiles(), ["alt", "raider"])
        XCTAssertEqual(
            try String(contentsOf: layout.profiles.appendingPathComponent("raider/ffxivConfig/FFXIV.cfg"), encoding: .utf8),
            "main")
        XCTAssertEqual(try names(in: layout.syncState), ["alt.json"])
        XCTAssertEqual(defaults.string(forKey: "profile"), "raider")

        XCTAssertNil(controller.renameProfile("raider", to: "Raider"), "only the letter case changes")
        XCTAssertNil(controller.renameProfile("alt", to: "crafter"))
        XCTAssertEqual(try names(in: layout.profiles), ["Raider", "crafter"])
        XCTAssertEqual(controller.selectedProfile, "Raider", "another profile's new name leaves the choice alone")
    }

    func testDeletingAProfileTrashesItsFolderAndPicksTheDefaultIfItWasSelected() throws {
        let layout = try managedProfiles(["alt", "main"], records: ["alt", "main"])
        let defaults = MemorySettings()
        defaults.set("main", forKey: "profile")
        let controller = LaunchController(
            core: FakeCore(), defaults: defaults, dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"), layout: layout)
        var trashed: [String] = []
        let trash: (URL) throws -> Void = {
            trashed.append($0.lastPathComponent)
            try FileManager.default.removeItem(at: $0)
        }
        XCTAssertNotNil(controller.deleteProfile("main", trash: { _ in throw CocoaError(.fileWriteNoPermission) }))
        XCTAssertEqual(controller.selectedProfile, "main")
        XCTAssertEqual(controller.profiles(), ["alt", "main"])

        XCTAssertNil(controller.deleteProfile("alt", trash: trash))
        XCTAssertEqual(controller.selectedProfile, "main")
        XCTAssertNil(controller.deleteProfile("main", trash: trash))
        XCTAssertEqual(trashed, ["alt", "main"])
        XCTAssertEqual(defaults.string(forKey: "profile"), "")
        XCTAssertEqual(try names(in: layout.syncState), [])

        // A folder deleted by hand leaves its record; adding the name again must not reuse it.
        try Data("{}".utf8).write(to: layout.syncState.appendingPathComponent("main.json"))
        XCTAssertNil(controller.createProfile("main"))
        XCTAssertEqual(try names(in: layout.syncState), [])
    }

    func testALinkOrARunningFlowKeepsProfilesAsTheyAre() async throws {
        let defaults = MemorySettings()
        let dir = try profilesFolder(["alt"])
        let controller = makeController(FakeCore(), gameDir: try gameDir(), defaults: defaults, profilesDir: dir)
        controller.start(arguments: ["--profile", "raider"])
        XCTAssertNotNil(controller.renameProfile("alt", to: "b"))
        await waitFor { controller.phase == .ready }
        XCTAssertNotNil(controller.renameProfile("alt", to: "b"))
        XCTAssertNotNil(controller.deleteProfile("alt", trash: { _ in XCTFail("trashed") }))
        XCTAssertEqual(controller.profiles(), ["alt"])
    }

    func testANewProfileOrDefaultFolderPullsAfreshLikeANewSyncFolder() async throws {
        for change in ["profile", "defaultUserDir"] {
            for state in settledStates {
                let core = FakeCore()
                let (controller, _) = try await reach(state, core, arguments: [])
                core.pullReplies = [:]
                if change == "profile" { controller.selectedProfile = "alt" } else {
                    controller.defaultUserDir = "/elsewhere"
                }
                XCTAssertEqual(controller.phase, .syncing, "\(change) \(state): enters syncing at once")
                await waitFor { controller.phase == .ready }
                let expected = change == "profile" ? "/tmp/profiles/alt/ffxivConfig" : "/elsewhere"
                XCTAssertEqual(core.lastSpec?.userPath, expected, "\(change) \(state)")
                XCTAssertEqual(controller.primaryAction, .launch, "\(change) \(state): no retry is left")
            }
            for state in [PreLaunchSyncState.pulling, .resolving] {
                let core = FakeCore()
                let (controller, gate) = try await reach(state, core, arguments: [])
                controller.selectedProfile = "alt"
                controller.defaultUserDir = "/elsewhere"
                XCTAssertEqual(controller.selectedProfile, "", "\(state): refused while a sync call runs")
                XCTAssertEqual(controller.defaultUserDir, "", "\(state): refused while a sync call runs")
                gate?.signal()
                await waitFor { controller.phase == .ready }
            }
        }
    }

    func testLoginStagesLockFieldsAndFailureUnlocks() async throws {
        let core = FakeCore()
        core.loginOK = false
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }

        beginLogin(controller)
        XCTAssertEqual(controller.primaryAction, .loggingIn)
        XCTAssertTrue(controller.loginBusy)
        XCTAssertFalse(controller.fieldsLocked, "the page locks itself while submitting")

        let ok = await login(controller)
        XCTAssertFalse(ok)
        XCTAssertEqual(controller.loginStage, .failed("bad otp"))
        XCTAssertEqual(controller.primaryAction, .launch)
        XCTAssertFalse(controller.loginBusy)

        controller.loginEnded(attempt: beginLogin(controller), message: "reCAPTCHA 驗證失敗")
        XCTAssertEqual(controller.loginStage, .failed("reCAPTCHA 驗證失敗"))
        XCTAssertFalse(controller.loginBusy)
    }

    func testAcceptsSubmitOnlyWhileVerifyingAndVerifyingBlocksRestarts() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }

        let unasked = await controller.submitLogin(credentials, attempt: 1)
        XCTAssertFalse(unasked.ok, "no submit_login without verifying first")
        XCTAssertNil(core.lastRun)
        XCTAssertNil(controller.loginStage)

        beginLogin(controller)
        XCTAssertFalse(controller.canChangeSettings)
        let resets = core.intents.filter { $0 == .reset }.count
        controller.start(arguments: ["aetheryte://launch"])
        XCTAssertEqual(core.intents.filter { $0 == .reset }.count, resets, "deep link ignored")
        controller.syncDir = "/elsewhere"
        XCTAssertEqual(controller.phase, .ready)
        XCTAssertEqual(core.syncCalls, [])
    }

    func testLaunchReservesTheLoginBeforeThePageVerifies() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir(), syncDir: "/sync")
        controller.start(arguments: ["--profile", "raider"])
        await waitFor { controller.phase == .ready }
        XCTAssertNil(controller.requestLogin(), "no Launch before reCAPTCHA loads")

        controller.pageReady(recaptchaLoaded: true)
        controller.loginVerifying(attempt: 1)
        XCTAssertNil(controller.loginStage, "verifying without a pending request is stale")

        let first = try XCTUnwrap(controller.requestLogin())
        XCTAssertEqual(controller.loginStage, .requested)
        XCTAssertFalse(controller.fieldsLocked, "a locked page would drop request_submit")
        XCTAssertTrue(controller.loginBusy)
        XCTAssertFalse(controller.canChangeSettings)
        let intents = core.intents.count
        controller.start(arguments: ["aetheryte://launch?profile=other"])
        XCTAssertEqual(core.intents.count, intents, "deep link waits for the pending login")
        XCTAssertEqual(controller.phase, .ready)

        controller.loginEnded(attempt: first, message: nil)
        XCTAssertNil(controller.loginStage, "submit_error (invalid) releases the reservation")

        let second = try XCTUnwrap(controller.requestLogin())
        controller.loginVerifying(attempt: second)
        let ok = await controller.submitLogin(credentials, attempt: second)
        XCTAssertTrue(ok.ok)
        await waitFor { core.lastRun != nil }
        XCTAssertEqual(core.lastRun?.userPath, "/tmp/profiles/raider/ffxivConfig")
    }

    func testLaunchFromReadyKeepsThePageUnlockedUntilTheGameRuns() async throws {
        let controller = makeController(FakeCore(), gameDir: try gameDir())
        XCTAssertTrue(controller.fieldsLocked, "busy phases lock the page")
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        controller.pageReady(recaptchaLoaded: true)
        controller.formChanged(email: "a@b.c")

        let attempt = try XCTUnwrap(controller.requestLogin())
        XCTAssertFalse(controller.fieldsLocked)
        controller.loginVerifying(attempt: attempt)
        XCTAssertFalse(controller.fieldsLocked)

        let ok = await controller.submitLogin(credentials, attempt: attempt)
        XCTAssertTrue(ok.ok)
        await waitFor { controller.gameStartedAt != nil || controller.phase == .ready }
        if case .gameRunning = controller.phase { XCTAssertTrue(controller.fieldsLocked) }
    }

    func testReloadedPageCancelsALoginWaitingForVerification() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let attempt = beginLogin(controller)
        XCTAssertEqual(controller.loginStage, .verifying)
        controller.formChanged(email: "a@b.c")

        controller.pageReady(recaptchaLoaded: true)
        XCTAssertNil(controller.loginStage)
        XCTAssertTrue(controller.canChangeSettings)
        XCTAssertEqual(controller.primaryAction, .launch)

        let late = await controller.submitLogin(credentials, attempt: attempt)
        XCTAssertFalse(late.ok, "the old page's submit_login is dropped")
        XCTAssertNil(core.lastRun)

        let resets = core.intents.filter { $0 == .reset }.count
        controller.start(arguments: ["aetheryte://launch"])
        await waitFor { controller.phase == .ready }
        XCTAssertEqual(core.intents.filter { $0 == .reset }.count, resets + 1, "deep links work again")
    }

    func testReloadWhileSigningInDropsTheSession() async throws {
        let core = FakeCore()
        core.loginDelay = 0.3
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let attempt = beginLogin(controller)

        async let result = controller.submitLogin(credentials, attempt: attempt)
        await waitFor { controller.loginStage == .signingIn }
        controller.pageReady(recaptchaLoaded: true)
        let (ok, _) = await result
        XCTAssertFalse(ok)
        XCTAssertEqual(controller.phase, .ready)
        XCTAssertNil(controller.loginStage)
        XCTAssertNil(core.lastRun, "no game for a page that is gone")
    }

    func testAnswersForAnOlderAttemptAreDropped() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        controller.pageReady(recaptchaLoaded: true)

        let timeout = controller.submitTimeout
        controller.submitTimeout = .zero
        let old = try XCTUnwrap(controller.requestLogin())
        controller.loginEnded(attempt: old, message: nil)
        controller.submitTimeout = timeout
        let current = try XCTUnwrap(controller.requestLogin())
        XCTAssertNotEqual(old, current)

        // Let the old deadline fire while the new attempt is in the same stage.
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(controller.currentAttempt, current)
        controller.loginVerifying(attempt: old)
        XCTAssertEqual(controller.loginStage, .requested, "verifying for the old attempt is ignored")
        controller.loginEnded(attempt: old, message: "舊的錯誤")
        XCTAssertEqual(controller.loginStage, .requested, "submit_error for the old attempt is ignored")
        controller.loginVerifying(attempt: current)
        let stale = await controller.submitLogin(credentials, attempt: old)
        XCTAssertFalse(stale.ok)
        XCTAssertEqual(controller.loginStage, .verifying, "the current attempt is untouched")
        XCTAssertNil(core.lastRun)

        let ok = await controller.submitLogin(credentials, attempt: current)
        XCTAssertTrue(ok.ok)
        let again = await controller.submitLogin(credentials, attempt: current)
        XCTAssertFalse(again.ok, "an attempt is answered once")
    }

    func testPrimaryActionFollowsPhase() async throws {
        let core = FakeCore()
        core.exitCode = nil
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        _ = await login(controller)
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertEqual(controller.primaryAction, .retry)
        XCTAssertTrue(controller.primaryEnabled)
        XCTAssertNil(controller.gameStartedAt)
    }

    func testKeepsTargetVersionUntilPatched() async throws {
        let core = FakeCore()
        core.checkReplies = [
            #"{"ok":true,"result":{"needs_patch":true,"installed":{"game":"2026.11.02.0000.0000"},"patches":[{"repository":"game","version":"2026.11.04.0000.0000","name":"a","url":"u","size":1},{"repository":"ex1","version":"2026.11.09.0000.0000","name":"b","url":"u","size":1},{"repository":"game","version":"2026.11.05.0000.0000","name":"c","url":"u","size":1}],"total_bytes":10}}"#,
            #"{"ok":true,"result":{"needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0}}"#,
        ]
        core.installReply = #"{"ok":false,"error":"disk full"}"#
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { if case .failed = controller.phase { true } else { false } }
        XCTAssertEqual(controller.targetVersion, "2026.11.05.0000.0000")
        XCTAssertEqual(controller.gameVersion, "2026.11.02.0000.0000")
    }

    func testFeedsHideWorldsAndNewsOnFailure() async {
        let core = FakeCore()
        let feeds = FeedsModel(core: core)
        XCTAssertEqual(feeds.worldsSummary, .loading)
        await feeds.load()
        XCTAssertEqual(feeds.worlds?.map(\.name), ["伊弗利特", "鳳凰"])
        XCTAssertEqual(feeds.worldsSummary, .maintenance)
        XCTAssertNotNil(feeds.worldsUpdated)
        XCTAssertNil(feeds.news)
        XCTAssertTrue(feeds.newsFailed)
        XCTAssertEqual(feeds.links?.member, "m")

        core.worldsReply = #"{"ok":false,"error":"offline"}"#
        core.newsReply = #"{"ok":true,"result":{"banners":[],"items":[{"title":"t","date":"12/16","category":"event","link":"l","pinned":true}]}}"#
        let updated = feeds.worldsUpdated
        await feeds.load()
        XCTAssertEqual(feeds.worlds?.map(\.name), ["伊弗利特", "鳳凰"], "a failed refresh keeps the last list")
        XCTAssertEqual(feeds.worldsSummary, .maintenance, "not dimmed")
        XCTAssertEqual(feeds.worldsUpdated, updated)
        XCTAssertEqual(feeds.news?.items.first?.pinned, true)
        XCTAssertFalse(feeds.newsFailed)
    }

    func testWorldsAreUnavailableOnlyUntilANonEmptyListLoads() async {
        let core = FakeCore()
        core.worldsReply = #"{"ok":false,"error":"offline"}"#
        let feeds = FeedsModel(core: core)
        await feeds.reloadWorlds()
        XCTAssertEqual(feeds.worldsSummary, .unavailable)

        core.worldsReply = #"{"ok":true,"result":[]}"#
        await feeds.reloadWorlds()
        XCTAssertEqual(feeds.worldsSummary, .unavailable, "an empty list is no list")

        core.worldsReply = #"{"ok":true,"result":[{"name":"伊弗利特","status":1,"can_create":true}]}"#
        await feeds.reloadWorlds()
        XCTAssertEqual(feeds.worldsSummary, .normal)
        let updated = feeds.worldsUpdated

        core.worldsReply = #"{"ok":true,"result":[]}"#
        await feeds.reloadWorlds()
        XCTAssertEqual(feeds.worldsSummary, .normal, "an empty refresh keeps the last good list")
        XCTAssertEqual(feeds.worlds?.map(\.name), ["伊弗利特"])
        XCTAssertEqual(feeds.worldsUpdated, updated)
    }

    func testWorldsSummaryIsMaintenanceOnlyWhenAWorldIsDown() async {
        let core = FakeCore()
        let feeds = FeedsModel(core: core)
        let cases: [([Int], FeedsModel.WorldsSummary)] = [
            ([1, 1], .normal), ([1, 3], .normal), ([2, 1], .normal),
            ([3, 4], .normal), ([4, 0], .maintenance),
        ]
        for (statuses, expected) in cases {
            let worlds = statuses.enumerated()
                .map { #"{"name":"w\#($0.offset)","status":\#($0.element),"can_create":true}"# }
            core.worldsReply = #"{"ok":true,"result":["# + worlds.joined(separator: ",") + "]}"
            await feeds.reloadWorlds()
            XCTAssertEqual(feeds.worldsSummary, expected, "\(statuses)")
        }
    }

    // MARK: Login bridge ordering (page messages through LoginBridge)

    private func submitMessage(_ attempt: Int) -> [String: Any] {
        ["type": "submit_login", "attempt": attempt, "email": "e", "password": "p", "otp": "123456",
         "recaptchaToken": "t"]
    }

    func testOnlyAnAcceptedLoginRemembersItsEmail() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        let root = MemorySettings()
        let secrets = FakeSecrets()
        let accounts = AccountsModel(
            list: AccountList(root: root, region: RegionSettings(root: root, region: "tw"), code: "tw"),
            secrets: secrets, controller: controller)
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let bridge = LoginBridge(controller: controller)
        bridge.accounts = accounts
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        bridge.receive(["type": "validity", "valid": true, "email": "a@example.com"])

        for accepted in [false, true] {
            core.loginOK = accepted
            let attempt = try XCTUnwrap(controller.requestLogin())
            bridge.receive(["type": "verifying", "attempt": attempt])
            await bridge.receive(submitMessage(attempt))?.value
            XCTAssertEqual(accounts.list.here.map(\.email), accepted ? ["a@example.com"] : [])
        }
        let account = try XCTUnwrap(accounts.list.selected)
        XCTAssertFalse(account.savedPassword || account.savedTotp)
        XCTAssertEqual(secrets.stored, [:])
        await waitFor { self.finished == 1 }
    }

    func testBridgeDropsAStaleSubmitLoginWithoutALoginResult() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let bridge = LoginBridge(controller: controller)
        var sent: [[String: Any]] = []
        bridge.send = { sent.append($0) }
        bridge.receive(["type": "ready", "recaptchaLoaded": true])

        let old = try XCTUnwrap(controller.requestLogin())
        bridge.receive(["type": "submit_error", "attempt": old, "reason": "invalid"])
        let current = try XCTUnwrap(controller.requestLogin())
        bridge.receive(["type": "verifying", "attempt": current])

        await bridge.receive(submitMessage(old))?.value
        XCTAssertTrue(sent.filter { $0["type"] as? String == "login_result" }.isEmpty,
                      "a login_result would make the page drop the current attempt")
        XCTAssertEqual(controller.loginStage, .verifying)
        XCTAssertNil(core.lastRun)
    }

    func testVerifyingTimesOutWithALoginResult() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.verifyTimeout = .milliseconds(100)
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let bridge = LoginBridge(controller: controller)
        var sent: [[String: Any]] = []
        bridge.send = { sent.append($0) }
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        let attempt = try XCTUnwrap(controller.requestLogin())
        bridge.receive(["type": "verifying", "attempt": attempt])
        XCTAssertFalse(controller.canChangeSettings)

        await waitFor { if case .failed = controller.loginStage { true } else { false } }
        XCTAssertTrue(controller.canChangeSettings, "a reCAPTCHA that never answers must not hold the app")
        XCTAssertEqual(controller.primaryAction, .launch)
        XCTAssertFalse(sent.contains { $0["type"] as? String == "reset" }, "the typed fields stay")
        let result = try XCTUnwrap(sent.last { $0["type"] as? String == "login_result" })
        XCTAssertEqual(result["ok"] as? Bool, false)
        XCTAssertEqual(result["message"] as? String, "安全驗證逾時，請再試一次")

        Words.shared.pick("en")
        defer { Words.shared.pick("zh-TW") }
        bridge.sendLocale()
        XCTAssertEqual(sent.last?["value"] as? String, "en")
        XCTAssertEqual(
            sent.last?["error"] as? String, "The security check timed out. Try again", "the shown error follows")

        await bridge.receive(submitMessage(attempt))?.value
        XCTAssertNil(core.lastRun, "a late answer to the timed-out attempt is ignored")
    }

    func testSubmittingTimesOutWithALoginResult() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.submitTimeout = .milliseconds(100)
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let bridge = LoginBridge(controller: controller)
        var sent: [[String: Any]] = []
        bridge.send = { sent.append($0) }
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        let attempt = try XCTUnwrap(controller.requestLogin())
        XCTAssertFalse(controller.canChangeSettings)

        await waitFor { if case .failed = controller.loginStage { true } else { false } }
        XCTAssertEqual(controller.loginStage, .failed(.key("login.verify_timeout")),
                       "a page that never says verifying must not hold the app")
        XCTAssertTrue(controller.canChangeSettings)
        XCTAssertEqual(controller.primaryAction, .launch)
        let result = try XCTUnwrap(sent.last { $0["type"] as? String == "login_result" })
        XCTAssertEqual(result["ok"] as? Bool, false)
        XCTAssertEqual(result["message"] as? String, "安全驗證逾時，請再試一次")

        bridge.receive(["type": "verifying", "attempt": attempt])
        XCTAssertEqual(controller.loginStage, .failed(.key("login.verify_timeout")), "late verifying ignored")
    }

    func testASubmitErrorGetsNoLoginResult() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let bridge = LoginBridge(controller: controller)
        var sent: [[String: Any]] = []
        bridge.send = { sent.append($0) }
        bridge.receive(["type": "ready", "recaptchaLoaded": true])

        for reason in ["invalid", "recaptcha"] {
            let attempt = try XCTUnwrap(controller.requestLogin())
            var error: [String: Any] = ["type": "submit_error", "attempt": attempt, "reason": reason]
            if reason == "recaptcha" { error["message"] = "無法載入安全驗證" }
            bridge.receive(error)
            XCTAssertNil(controller.currentAttempt, "\(reason): the attempt ended")
        }
        XCTAssertFalse(sent.contains { $0["type"] as? String == "login_result" },
                       "the page shows its own error; the host never echoes it")
        XCTAssertEqual(controller.primaryAction, .launch)
    }

    func testAResetUnlocksThePageAndTheHostRelocksIt() {
        let bridge = LoginBridge(controller: makeController(FakeCore(), gameDir: "/nonexistent"))
        var locks: [Bool] = []
        var resets = 0
        bridge.send = {
            if $0["type"] as? String == "lock" { locks.append($0["value"] as! Bool) }
            if $0["type"] as? String == "reset" { resets += 1 }
        }
        bridge.setLocked(true)
        XCTAssertEqual(locks, [], "the page is not there yet")
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        XCTAssertEqual(locks, [true])
        bridge.setLocked(true)
        XCTAssertEqual(locks, [true], "no change, nothing sent")

        bridge.reset()
        XCTAssertEqual(resets, 1)
        XCTAssertEqual(locks, [true, true], "reset unlocked the page; the host still wants it locked")
        bridge.setLocked(false)
        XCTAssertEqual(locks, [true, true, false])
        bridge.reset()
        XCTAssertEqual(locks, [true, true, false], "already unlocked, as the page is after reset")
        XCTAssertEqual(bridge.pageLocked, false)
    }

    func testAReloadedPageForgetsTheLastLoginFailure() async throws {
        let core = FakeCore()
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let bridge = LoginBridge(controller: controller)
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        let attempt = try XCTUnwrap(controller.requestLogin())
        bridge.receive(["type": "submit_error", "attempt": attempt, "reason": "recaptcha", "message": "安全驗證失敗"])
        XCTAssertEqual(controller.loginStage, .failed("安全驗證失敗"))

        bridge.pageGone()
        XCTAssertNil(controller.loginStage, "the failure belonged to the page that went away")
        bridge.receive(["type": "ready", "recaptchaLoaded": false])
        XCTAssertNil(controller.loginStage, "so the reCAPTCHA-failed notice can show")
        XCTAssertEqual(controller.recaptchaLoaded, false)
    }

    func testEveryReadyPrefillsTheLastEmail() {
        let controller = makeController(FakeCore(), gameDir: "/nonexistent")
        let bridge = LoginBridge(controller: controller)
        var sent: [[String: Any]] = []
        bridge.send = { sent.append($0) }
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        XCTAssertFalse(sent.contains { $0["type"] as? String == "prefill" }, "nothing to give back yet")

        bridge.receive(["type": "validity", "valid": false, "email": "raider@example.com"])
        bridge.pageGone()
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        let prefill = sent.last { $0["type"] as? String == "prefill" }
        XCTAssertEqual(prefill?["email"] as? String, "raider@example.com")
    }

    func testAPageReloadWhileTheGameStartsKeepsTheLauncherBusy() async throws {
        let core = FakeCore()
        core.startDelay = 0.3
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let bridge = LoginBridge(controller: controller)
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        let attempt = try XCTUnwrap(controller.requestLogin())
        bridge.receive(["type": "verifying", "attempt": attempt])
        await bridge.receive(submitMessage(attempt))?.value
        XCTAssertEqual(controller.phase, .gameRunning(pid: nil))

        bridge.pageGone()
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        XCTAssertEqual(controller.phase, .gameRunning(pid: nil), "the page cannot cancel a starting game")
        XCTAssertFalse(controller.canChangeSettings)
        XCTAssertNotEqual(controller.primaryAction, .launch)
        await waitFor { core.intents.contains(.gameStarted(pid: 42)) }
        XCTAssertTrue(core.intents.contains(.gameStarted(pid: 42)), "the start goes on after the reload")
    }

    func testBridgeKeepsTheSizeSentBeforeReady() async {
        let bridge = LoginBridge(controller: makeController(FakeCore(), gameDir: "/nonexistent"))
        var heights: [Double] = []
        bridge.onSize = { heights.append($0) }
        bridge.receive(["type": "size", "height": 212.0])
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        XCTAssertEqual(heights, [212], "the page measures itself before reCAPTCHA lets it say ready")
    }

    func testBridgeCancelsTheLoginWhenThePageGoesAwayWhileSigningIn() async throws {
        let core = FakeCore()
        core.loginDelay = 0.3
        let controller = makeController(core, gameDir: try gameDir())
        controller.start(arguments: [])
        await waitFor { controller.phase == .ready }
        let bridge = LoginBridge(controller: controller)
        var sent: [[String: Any]] = []
        bridge.send = { sent.append($0) }
        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        let attempt = try XCTUnwrap(controller.requestLogin())
        bridge.receive(["type": "verifying", "attempt": attempt])

        let login = bridge.receive(submitMessage(attempt))
        await waitFor { controller.loginStage == .signingIn }
        bridge.pageGone()
        await login?.value
        XCTAssertNil(core.lastRun, "the session of a page that died must not start the game")
        XCTAssertEqual(controller.phase, .ready)
        XCTAssertNil(controller.loginStage)

        bridge.receive(["type": "ready", "recaptchaLoaded": true])
        XCTAssertEqual(controller.primaryAction, .launch)
        XCTAssertTrue(sent.filter { $0["type"] as? String == "login_result" }.isEmpty)
    }
}

private extension String {
    var sortedJSON: String {
        let object = try! JSONSerialization.jsonObject(with: Data(utf8))
        let data = try! JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        return String(decoding: data, as: UTF8.self)
    }
}

private final class Recorder<Value> {
    var values: [Value] = []
}
