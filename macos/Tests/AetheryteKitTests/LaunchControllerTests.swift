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
}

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

@MainActor
final class LaunchControllerTests: XCTestCase {
    private func makeController(_ core: FakeCore, gameDir: String) -> LaunchController {
        let defaults = UserDefaults(suiteName: "aetheryte-tests-\(UUID())")!
        let controller = LaunchController(
            core: core, defaults: defaults,
            dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"),
            profilesDir: URL(fileURLWithPath: "/tmp/profiles"))
        controller.gameDir = gameDir
        return controller
    }

    private func waitFor(_ condition: @escaping () -> Bool) async {
        for _ in 0..<200 where !condition() { try? await Task.sleep(nanoseconds: 10_000_000) }
    }

    private func gameDir() throws -> String {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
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
        XCTAssertEqual(core.lastRun?.userPath, "/tmp/profiles/raider/ffxivConfig")
        XCTAssertTrue(core.intents.contains(.gameStarted(pid: 42)))
        XCTAssertTrue(core.intents.contains(.gameExited(exitCode: 0)))
        XCTAssertEqual(Array(core.intents.suffix(3)), [
            .reset, .start(args: ["--profile", "raider"]), .updateChecked(needsPatch: false),
        ])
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
}

private extension String {
    var sortedJSON: String {
        let object = try! JSONSerialization.jsonObject(with: Data(utf8))
        let data = try! JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        return String(decoding: data, as: UTF8.self)
    }
}
