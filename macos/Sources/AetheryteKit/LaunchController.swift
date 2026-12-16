import Foundation

/// Drives the macOS launch flow; the view only renders its published state.
@MainActor
public final class LaunchController: ObservableObject {
    public enum Phase: Equatable, Sendable {
        case checkingRuntime
        case installingRuntime
        case ready
        case loggingIn
        case gameRunning(pid: UInt32?)
        case failed(String)
    }

    @Published public private(set) var phase: Phase = .checkingRuntime
    @Published public private(set) var wineStatus: WineStatus?
    @Published public private(set) var progress: InstallProgress?
    /// Counts finished game runs so the login page can clear the previous session's state.
    @Published public private(set) var finishedRuns = 0
    @Published public var gameDir: String {
        didSet { defaults.set(gameDir, forKey: Self.gameDirKey) }
    }
    @Published public var arch: MacArch {
        didSet {
            defaults.set(arch.rawValue, forKey: Self.archKey)
            if oldValue != arch { prepareRuntime() }
        }
    }

    private let core: CoreAPI
    private let defaults: UserDefaults
    private let dataDir: URL
    private let profilesDir: URL
    private var arguments: [String] = []
    private static let gameDirKey = "gameDir"
    private static let archKey = "wineArch"

    public init(core: CoreAPI, defaults: UserDefaults = .standard, dataDir: URL, profilesDir: URL) {
        self.core = core
        self.defaults = defaults
        self.dataDir = dataDir
        self.profilesDir = profilesDir
        gameDir = defaults.string(forKey: Self.gameDirKey) ?? ""
        arch = defaults.string(forKey: Self.archKey).flatMap(MacArch.init(rawValue:)) ?? .x86_64Rosetta
    }

    public var gameExecutable: URL {
        URL(fileURLWithPath: gameDir).appendingPathComponent("game/ffxiv_dx11.exe")
    }

    public var canLogin: Bool { phase == .ready }

    public var canChangeRuntime: Bool {
        switch phase {
        case .ready, .failed: true
        default: false
        }
    }

    /// CLI arguments and `aetheryte://` URLs go to the core unparsed.
    public func start(arguments: [String]) {
        if case .gameRunning = phase { return }
        if phase == .loggingIn { return }
        self.arguments = arguments
        rearm()
        prepareRuntime()
    }

    /// Brings the core back to AwaitingLogin with the original launch arguments.
    private func rearm() {
        core.dispatch(.reset)
        core.dispatch(.start(args: arguments))
        // M2 has no patcher yet, so the update check always passes.
        core.dispatch(.updateChecked(needsPatch: false))
    }

    public func prepareRuntime() {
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
                    phase = .ready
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
                Task { @MainActor [weak self] in self?.progress = event }
            }
        }
        progress = nil
        if result.ok {
            wineStatus = core.wineStatus(request).status
            phase = .ready
        } else {
            phase = .failed("Wine 安裝失敗：\(result.error ?? "未知錯誤")")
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
                Task { @MainActor [weak self] in
                    self?.core.dispatch(.gameStarted(pid: pid))
                    self?.phase = .gameRunning(pid: pid)
                }
            }
        }
        if let code = result.exitCode {
            core.dispatch(.gameExited(exitCode: code))
            // Sync arrives in M3; finish the cycle so the next launch starts from Idle.
            core.dispatch(.syncFinished)
            rearm()
            phase = .ready
            finishedRuns += 1
        } else {
            let message = result.error ?? "遊戲啟動失敗"
            core.dispatch(.fail(kind: "runtime", message: message))
            rearm()
            phase = .failed(message)
            finishedRuns += 1
        }
    }

    private func userPath() -> URL? {
        guard let profile = core.state().profile, !profile.isEmpty else { return nil }
        return profilesDir.appendingPathComponent(profile).appendingPathComponent("ffxivConfig")
    }

    private static func background<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async { continuation.resume(returning: work()) }
        }
    }
}
