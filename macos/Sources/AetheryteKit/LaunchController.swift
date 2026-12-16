import Foundation

/// Where the launcher keeps its settings; tests pass one that never touches the disk.
public protocol SettingsStore {
    func string(forKey key: String) -> String?
    func set(_ value: Any?, forKey key: String)
}

extension UserDefaults: SettingsStore {}

/// Drives the macOS launch flow; the view only renders its published state.
@MainActor
public final class LaunchController: ObservableObject {
    public enum Phase: Equatable, Sendable {
        case checkingRuntime
        case installingRuntime
        case checkingUpdate
        /// The folder is empty or holds an unfinished install; installing waits for the user.
        case awaitingInstall(InstallOffer)
        case patching
        case syncing
        case ready
        case loggingIn
        case gameRunning(pid: UInt32?)
        /// A conflict found after the game ends finishes the session once it is resolved.
        case conflict([ConflictFile], afterGame: Bool)
        case failed(String)
    }

    @Published public private(set) var phase: Phase = .checkingRuntime
    @Published public private(set) var wineStatus: WineStatus?
    @Published public private(set) var progress: InstallProgress?
    @Published public private(set) var patchProgress: PatchProgress?
    /// The installed game version, shown once the update check succeeds.
    @Published public private(set) var gameVersion: String?
    @Published public private(set) var profile: String?
    /// Counts finished game runs so the login page can clear the previous session's state.
    @Published public private(set) var finishedRuns = 0
    @Published public var gameDir: String {
        didSet {
            defaults.set(gameDir, forKey: Self.gameDirKey)
            if oldValue != gameDir && canChangeSettings { restart() }
        }
    }
    @Published public var syncDir: String {
        didSet {
            defaults.set(syncDir, forKey: Self.syncDirKey)
            if oldValue != syncDir && phase == .ready { Task { await pullSettings() } }
        }
    }
    @Published public var arch: MacArch {
        didSet {
            defaults.set(arch.rawValue, forKey: Self.archKey)
            if oldValue != arch { restart() }
        }
    }

    /// The game exited and its settings are pushed: nothing is left for the launcher to do.
    public var onFinished: (() -> Void)?
    /// A finished game needs the user (conflict or failure) while the window may be hidden.
    public var onAttention: ((String) -> Void)?

    private let core: CoreAPI
    private let defaults: SettingsStore
    private let dataDir: URL
    private let profilesDir: URL
    private let machine: String
    private var arguments: [String] = []
    /// Set when a push after the game failed, so retrying pushes instead of preparing again.
    private var pushPending = false
    private static let gameDirKey = "gameDir"
    private static let syncDirKey = "syncDir"
    private static let archKey = "wineArch"

    public init(
        core: CoreAPI, defaults: SettingsStore = UserDefaults.standard, dataDir: URL, profilesDir: URL,
        machine: String = "Mac"
    ) {
        self.core = core
        self.defaults = defaults
        self.dataDir = dataDir
        self.profilesDir = profilesDir
        self.machine = machine
        gameDir = defaults.string(forKey: Self.gameDirKey) ?? core.defaultGameDir() ?? ""
        syncDir = defaults.string(forKey: Self.syncDirKey) ?? ""
        arch = defaults.string(forKey: Self.archKey).flatMap(MacArch.init(rawValue:)) ?? .x86_64Rosetta
    }

    public var gameExecutable: URL {
        URL(fileURLWithPath: gameDir).appendingPathComponent("game/ffxiv_dx11.exe")
    }

    public var canLogin: Bool { phase == .ready }

    public var canChangeSettings: Bool {
        switch phase {
        case .ready, .failed, .awaitingInstall, .conflict(_, afterGame: false): true
        default: false
        }
    }

    /// Only profiles sync; without one the game keeps its default settings folder.
    public var syncSpec: SyncSpec? {
        guard !syncDir.isEmpty, let profile, let userPath = userPath() else { return nil }
        return SyncSpec(
            userPath: userPath.path,
            store: syncDir,
            profile: profile,
            stateFile: dataDir.appendingPathComponent("sync/\(profile).json").path,
            machine: machine)
    }

    /// CLI arguments and `aetheryte://` URLs go to the core unparsed.
    public func start(arguments: [String]) {
        switch phase {
        case .patching, .gameRunning, .loggingIn, .syncing, .conflict(_, afterGame: true): return
        default: break
        }
        self.arguments = arguments
        rearm()
        profile = core.state().profile
        prepareRuntime()
    }

    /// Brings the core back to CheckingUpdate with the original launch arguments.
    private func rearm() {
        core.dispatch(.reset)
        core.dispatch(.start(args: arguments))
    }

    /// Runs the whole preparation again: runtime, update check and patching, settings pull.
    private func restart() {
        rearm()
        prepareRuntime()
    }

    public func retry() {
        if pushPending {
            core.dispatch(.retry)
            Task { await pushSettings() }
        } else {
            restart()
        }
    }

    private func prepareRuntime() {
        let request = WineRequest(dataDir: dataDir.path, arch: arch)
        phase = .checkingRuntime
        let core = core
        Task {
            let result = await Self.background { core.wineStatus(request) }
            guard let status = result.status else {
                phase = .failed(result.error ?? "無法取得 Wine 狀態")
                return
            }
            wineStatus = status
            switch status.host {
            case .supported:
                if status.runtimeReady && status.prefixReady {
                    await updateGame()
                } else {
                    await install(request)
                }
            case .rosettaMissing:
                phase = .failed("需要 Rosetta 2：請在終端機執行 softwareupdate --install-rosetta")
            case .macosTooOld:
                phase = .failed("ARM64EC 執行環境需要 macOS 27 以上，請改用 x86_64（Rosetta）")
            case .unsupportedHost:
                phase = .failed("這台 Mac 不支援所選的執行環境")
            }
        }
    }

    private func install(_ request: WineRequest) async {
        phase = .installingRuntime
        let core = core
        let result = await Self.background {
            core.installWine(request) { event in
                Task { @MainActor in self.progress = event }
            }
        }
        progress = nil
        if result.ok {
            wineStatus = core.wineStatus(request).status
            await updateGame()
        } else {
            phase = .failed("Wine 安裝失敗：\(result.error ?? "未知錯誤")")
        }
    }

    /// Checks the game version and patches before login; login stays closed until it succeeds.
    private func updateGame() async {
        phase = .checkingUpdate
        let core = core
        let request = PatchRequest(gameDir: gameDir)
        let checked = await Self.background { core.patchCheck(request) }
        guard let check = checked.result else {
            return updateFailed(kind: "network", checked.error)
        }
        gameVersion = check.installed.game
        if let state = check.state, state != "installed" {
            phase = .awaitingInstall(InstallOffer(
                resume: state == "installing", downloadBytes: check.totalBytes,
                installedBytes: check.installedBytes ?? 0))
            return
        }
        core.dispatch(.updateChecked(needsPatch: check.needsPatch))
        if check.needsPatch {
            guard await patch(request) else { return }
        }
        await pullSettings()
    }

    /// Installs the whole game after the user agreed to the offer, then continues to login.
    public func installGame() {
        guard case .awaitingInstall = phase else { return }
        core.dispatch(.updateChecked(needsPatch: true))
        let request = PatchRequest(gameDir: gameDir, installGame: true)
        Task {
            guard await patch(request) else { return }
            await pullSettings()
        }
    }

    /// Updates or installs the game with progress; false once a failure has been reported.
    private func patch(_ request: PatchRequest) async -> Bool {
        phase = .patching
        let core = core
        let installed = await Self.background {
            core.installPatch(request) { event in
                Task { @MainActor in self.patchProgress = event }
            }
        }
        patchProgress = nil
        guard installed.ok else {
            updateFailed(kind: "patch", installed.error)
            return false
        }
        core.dispatch(.patchFinished)
        let after = await Self.background { core.patchCheck(PatchRequest(gameDir: request.gameDir)) }
        gameVersion = after.result?.installed.game ?? gameVersion
        return true
    }

    /// Leaves the core in CheckingUpdate so Retry can run the whole preparation again.
    private func updateFailed(kind: String, _ error: String?) {
        let message = "遊戲更新失敗：\(error ?? "未知錯誤")"
        core.dispatch(.fail(kind: kind, message: message))
        rearm()
        phase = .failed(message)
    }

    /// Before login, so a conflict is settled before the OTP starts its clock.
    private func pullSettings() async {
        guard let spec = syncSpec else {
            phase = .ready
            return
        }
        phase = .syncing
        let core = core
        let result = await Self.background { core.syncPull(spec) }
        switch result.result {
        case .conflict(let files)?:
            phase = .conflict(files, afterGame: false)
        case _? where result.ok:
            phase = .ready
        default:
            phase = .failed("角色設定同步失敗：\(result.error ?? "未知錯誤")")
        }
    }

    /// Handles the web page's `submit_login`; returns the message for `login_result`.
    public func submitLogin(_ request: LoginRequest) async -> (ok: Bool, message: String?) {
        guard phase == .ready else { return (false, "執行環境尚未就緒") }
        guard FileManager.default.isReadableFile(atPath: gameExecutable.path) else {
            return (false, "找不到遊戲執行檔：\(gameExecutable.path)")
        }
        phase = .loggingIn
        let core = core
        let response = await Self.background { core.login(request) }
        guard response.ok, let session = response.session else {
            phase = .ready
            return (false, response.error ?? "登入失敗")
        }
        core.dispatch(.submitLogin)
        core.dispatch(.loginSucceeded(
            sessionId: session.sessionId,
            remainSeconds: session.remainSeconds,
            subscriptionType: session.subscriptionType))

        let run = GameRunRequest(
            gameDir: gameDir,
            userPath: userPath()?.path,
            sessionId: session.sessionId,
            arch: arch,
            dataDir: dataDir.path)
        phase = .gameRunning(pid: nil)
        Task { await runGame(run) }
        return (true, nil)
    }

    private func runGame(_ request: GameRunRequest) async {
        let core = core
        let result = await Self.background {
            core.runGame(request) { pid in
                Task { @MainActor in
                    self.core.dispatch(.gameStarted(pid: pid))
                    self.phase = .gameRunning(pid: pid)
                }
            }
        }
        if let code = result.exitCode {
            core.dispatch(.gameExited(exitCode: code))
            await pushSettings()
        } else {
            fail(kind: "runtime", result.error ?? "遊戲啟動失敗")
        }
    }

    private func pushSettings() async {
        pushPending = false
        guard let spec = syncSpec else { return finish() }
        phase = .syncing
        let core = core
        let result = await Self.background { core.syncPush(spec) }
        switch result.result {
        case .conflict(let files)?:
            phase = .conflict(files, afterGame: true)
            onAttention?("角色設定在其他電腦上也改過，請選擇要保留的版本")
        case _? where result.ok:
            finish()
        default:
            pushPending = true
            fail(kind: "sync", "角色設定同步失敗：\(result.error ?? "未知錯誤")", rearm: false)
        }
    }

    /// Applies the user's choice per conflicting file and pushes the merged settings.
    public func resolve(_ choices: [String: SyncSide]) {
        guard case .conflict(_, let afterGame) = phase, let spec = syncSpec else { return }
        phase = .syncing
        let core = core
        Task {
            let result = await Self.background { core.syncResolve(spec, choices: choices) }
            switch result.result {
            case .conflict(let files)?:
                phase = .conflict(files, afterGame: afterGame)
            case _? where result.ok:
                if afterGame { finish() } else { phase = .ready }
            default:
                pushPending = afterGame
                let message = "角色設定同步失敗：\(result.error ?? "未知錯誤")"
                if afterGame { fail(kind: "sync", message, rearm: false) } else { phase = .failed(message) }
            }
        }
    }

    private func finish() {
        core.dispatch(.syncFinished)
        rearm()
        // The version was checked right before this run; the next launch checks again.
        core.dispatch(.updateChecked(needsPatch: false))
        phase = .ready
        finishedRuns += 1
        onFinished?()
    }

    /// A failed push keeps the core in Error so `retry` returns it to Syncing.
    private func fail(kind: String, _ message: String, rearm: Bool = true) {
        core.dispatch(.fail(kind: kind, message: message))
        if rearm { self.rearm() }
        phase = .failed(message)
        finishedRuns += 1
        onAttention?(message)
    }

    private func userPath() -> URL? {
        guard let profile, !profile.isEmpty else { return nil }
        return profilesDir.appendingPathComponent(profile).appendingPathComponent("ffxivConfig")
    }

    private static func background<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async { continuation.resume(returning: work()) }
        }
    }
}
