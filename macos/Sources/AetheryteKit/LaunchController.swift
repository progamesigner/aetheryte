import Foundation

/// Where the launcher keeps its settings; tests pass one that never touches the disk.
public protocol SettingsStore {
    func object(forKey key: String) -> Any?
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
        case conflict(SyncConflict, afterGame: Bool)
        case failed(Message)
    }

    /// What the panel's main button offers; the view maps each case to its label.
    public enum PrimaryAction: Equatable, Sendable {
        case preparing, checking, install(resume: Bool), pausePatch, launch, loggingIn
        case hideLauncher, syncing, retry
        /// The conflict view brings its own apply button.
        case none
    }

    /// The login page's progress after the user pressed Launch.
    public enum LoginStage: Equatable, Sendable {
        /// Launch was accepted and `request_submit` sent; the page has not started reCAPTCHA yet.
        case requested
        case verifying, signingIn
        case failed(Message)
    }

    @Published public private(set) var phase: Phase = .checkingRuntime
    @Published public private(set) var wineStatus: WineStatus?
    @Published public private(set) var progress: InstallProgress?
    @Published public private(set) var patchProgress: PatchProgress?
    /// The installed game version, shown once the update check succeeds.
    @Published public private(set) var gameVersion: String?
    /// The game version the pending patches lead to, while an update is due.
    @Published public private(set) var targetVersion: String?
    /// The email typed so far on the login page.
    @Published public private(set) var accountEmail = ""
    /// nil until the page reports ready.
    @Published public private(set) var recaptchaLoaded: Bool?
    @Published public private(set) var loginStage: LoginStage?
    /// When the running game reported its PID, for the play time.
    @Published public private(set) var gameStartedAt: Date?
    /// The profile a --profile or ?profile= link named for this run; it wins over the saved one.
    /// Empty when the link named `default`, which means 預設.
    @Published public private(set) var linkProfile: String?
    /// Counts finished game runs so the login page can clear the previous session's state.
    @Published public private(set) var finishedRuns = 0
    // Settings are refused while locked (a flow runs, or the game's settings still await their
    // push), so nothing computed for the old value is ever applied under the new one.
    @Published private var storedGameDir: String
    public var gameDir: String {
        get { storedGameDir }
        set {
            guard newValue != storedGameDir, settingsWritable else { return }
            storedGameDir = newValue
            defaults.set(newValue, forKey: Self.gameDirKey)
            if started { restart() }
        }
    }
    @Published private var storedSyncDir: String
    public var syncDir: String {
        get { storedSyncDir }
        set {
            guard newValue != storedSyncDir, settingsWritable else { return }
            storedSyncDir = newValue
            defaults.set(newValue, forKey: Self.syncDirKey)
            if isPreLaunchSyncState { syncFolderChanged() }
        }
    }
    /// The profile chosen in Settings; empty is 預設 (the default settings folder).
    @Published private var storedProfile: String
    public var selectedProfile: String {
        get { storedProfile }
        set {
            guard newValue != storedProfile, settingsWritable else { return }
            storedProfile = newValue
            defaults.set(newValue, forKey: Self.profileKey)
            if isPreLaunchSyncState { syncFolderChanged() }
        }
    }
    /// Where the game keeps its settings when no profile is selected; empty is the region's folder.
    /// Changing it moves nothing.
    @Published private var storedDefaultUserDir: String
    public var defaultUserDir: String {
        get { storedDefaultUserDir }
        set {
            guard newValue != storedDefaultUserDir, settingsWritable else { return }
            storedDefaultUserDir = newValue
            defaults.set(newValue, forKey: Self.defaultUserDirKey)
            if isPreLaunchSyncState { syncFolderChanged() }
        }
    }
    @Published private var storedArch: MacArch
    public var arch: MacArch {
        get { storedArch }
        set {
            guard newValue != storedArch, settingsWritable else { return }
            storedArch = newValue
            appDefaults.set(newValue.rawValue, forKey: Self.archKey)
            if started { restart() }
        }
    }

    /// Read when the game starts, so a change needs no new preparation.
    @Published public var graphics: GraphicsSettings {
        didSet { if graphics != oldValue { appDefaults.set(JSON.encode(graphics), forKey: Self.graphicsKey) } }
    }

    /// Folder where Wine writes `game.log` and `game.prev.log`.
    public var logsDir: URL { dataDir.appendingPathComponent("logs", isDirectory: true) }

    /// Spawns `winecfg` for the current Wine prefix; returns an error message on failure.
    public func openWinecfg() async -> Message? {
        let request = WineRequest(dataDir: dataDir.path, arch: arch)
        let core = core
        let reply = await Self.background { core.openWinecfg(request) }
        return reply.ok ? nil : (reply.error ?? .key("common.unknown_error"))
    }

    /// Deletes and re-initializes the Wine prefix; refused while settings are locked.
    public func rebuildWinePrefix() async -> Message? {
        guard canChangeSettings else { return .key("common.unknown_error") }
        let request = WineRequest(dataDir: dataDir.path, arch: arch)
        let core = core
        let reply = await Self.background { core.rebuildWinePrefix(request) }
        return reply.ok ? nil : (reply.error ?? .key("common.unknown_error"))
    }

    /// Before the first start nothing runs yet, so the initial values are taken as they are.
    private var settingsWritable: Bool { !started || canChangeSettings }

    /// The game exited and its settings are pushed: nothing is left for the launcher to do.
    public var onFinished: (() -> Void)?
    /// A game that exits sooner than this never really ran: the launcher stays open and says so.
    public var minimumGameRun: TimeInterval = 10
    /// Why the last game run counts as failed; shown, instead of quitting, once its push is done.
    private var gameProblem: Message?
    /// From starting the game until it exited and its settings are pushed: quitting, or closing
    /// the window, asks first.
    @Published public private(set) var gameSessionActive = false
    /// A finished game needs the user (conflict or failure) while the window may be hidden.
    public var onAttention: ((Message) -> Void)?

    private let core: CoreAPI
    private let defaults: SettingsStore
    /// Launcher-wide settings: the Wine runtime is shared by every region.
    private let appDefaults: SettingsStore
    private let dataDir: URL
    private let layout: RegionLayout
    private let machine: String
    private var arguments: [String] = []
    /// Set when a push after the game failed, so retrying pushes instead of preparing again.
    private var pushPending = false
    private static let gameDirKey = "gameDir"
    private static let syncDirKey = "syncDir"
    private static let archKey = "wineArch"
    private static let graphicsKey = "graphics"
    private static let profileKey = "profile"
    private static let defaultUserDirKey = "defaultUserDir"

    public init(
        core: CoreAPI, defaults: SettingsStore = UserDefaults.standard, appDefaults: SettingsStore? = nil,
        dataDir: URL, layout: RegionLayout, machine: String = "Mac"
    ) {
        self.core = core
        self.defaults = defaults
        self.appDefaults = appDefaults ?? defaults
        self.dataDir = dataDir
        self.layout = layout
        self.machine = machine
        storedGameDir = defaults.string(forKey: Self.gameDirKey) ?? core.defaultGameDir() ?? ""
        storedSyncDir = defaults.string(forKey: Self.syncDirKey) ?? ""
        storedProfile = defaults.string(forKey: Self.profileKey) ?? ""
        storedDefaultUserDir = defaults.string(forKey: Self.defaultUserDirKey) ?? ""
        graphics = self.appDefaults.string(forKey: Self.graphicsKey)
            .flatMap { JSON.decode(GraphicsSettings.self, from: $0) } ?? GraphicsSettings()
        storedArch = self.appDefaults.string(forKey: Self.archKey).flatMap(MacArch.init(rawValue:)) ?? .x86_64Rosetta
    }

    public var gameExecutable: URL {
        URL(fileURLWithPath: gameDir).appendingPathComponent("game/ffxiv_dx11.exe")
    }

    /// The profile this run uses: the link's, else the one selected in Settings, else none (預設).
    public var profile: String? {
        let name = linkProfile ?? storedProfile
        return name.isEmpty ? nil : name
    }

    /// The default settings folder when `defaultUserDir` is empty.
    public var standardUserFolder: URL { layout.defaultUserDir }

    public var defaultUserFolder: URL {
        storedDefaultUserDir.isEmpty ? standardUserFolder : URL(fileURLWithPath: storedDefaultUserDir)
    }

    /// The game's settings (FFXIV.cfg, FFXIV_CHR… and log), passed to the game as its UserPath:
    /// the profile's folder, else the default folder. The core creates it when the game starts.
    public var gameSettingsFolder: URL {
        guard let profile else { return defaultUserFolder }
        return layout.profiles.appendingPathComponent(profile).appendingPathComponent("ffxivConfig")
    }

    /// The folders under the profiles folder, sorted; `default` is the sync name of 預設, not a profile.
    public func profiles() -> [String] {
        let entries = (try? FileManager.default.contentsOfDirectory(
            at: layout.profiles, includingPropertiesForKeys: [.isDirectoryKey], options: .skipsHiddenFiles)) ?? []
        return entries
            .filter { (try? $0.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true }
            .map(\.lastPathComponent)
            .filter { $0.lowercased() != Self.defaultSyncName }
            .sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }

    /// Creates the profile's ffxivConfig folder and selects it; returns why the name is refused.
    public func createProfile(_ name: String) -> Message? {
        if let refused = nameProblem(name) { return refused }
        do {
            try forgetSync(name)
            try FileManager.default.createDirectory(
                at: layout.profiles.appendingPathComponent(name).appendingPathComponent("ffxivConfig"),
                withIntermediateDirectories: true)
        } catch {
            return .key("profile.create_failed", ["error": .text(error.localizedDescription)])
        }
        selectedProfile = name
        return nil
    }

    /// Why a profile cannot take this name; `old` is the one being renamed, whose own name is free.
    private func nameProblem(_ name: String, renaming old: String? = nil) -> Message? {
        let allowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_")
        guard (1...32).contains(name.count), name.unicodeScalars.allSatisfy(allowed.contains) else {
            return .key("profile.name_bad")
        }
        // Compared without case: the Mac's file system would put both names in one folder.
        guard name.lowercased() != Self.defaultSyncName else { return .key("profile.name_reserved") }
        guard !profiles().contains(where: { $0 != old && $0.lowercased() == name.lowercased() }) else {
            return .key("profile.name_taken")
        }
        return nil
    }

    /// A link's profile holds for its run, and a running flow uses the folders.
    private var profilesWritable: Bool { settingsWritable && linkProfile == nil }
    private static let profilesBusy = Message.key("profile.busy")

    /// Renames the profile's folder and keeps it selected if it was; returns why it is refused.
    public func renameProfile(_ old: String, to new: String) -> Message? {
        guard profilesWritable else { return Self.profilesBusy }
        if old == new { return nil }
        if let refused = nameProblem(new, renaming: old) { return refused }
        do {
            try forgetSync(old)
            try forgetSync(new)
            try FileManager.default.moveItem(
                at: layout.profiles.appendingPathComponent(old), to: layout.profiles.appendingPathComponent(new))
        } catch {
            return .key("profile.rename_failed", ["error": .text(error.localizedDescription)])
        }
        objectWillChange.send()
        if isSelected(old) { selectedProfile = new }
        return nil
    }

    /// Moves the profile's folder to the Trash, and picks 預設 if it was selected; returns why it failed.
    public func deleteProfile(
        _ name: String, trash: (URL) throws -> Void = { try FileManager.default.trashItem(at: $0, resultingItemURL: nil) }
    ) -> Message? {
        guard profilesWritable else { return Self.profilesBusy }
        do {
            try forgetSync(name)
            try trash(layout.profiles.appendingPathComponent(name))
        } catch {
            return .key("profile.delete_failed", ["error": .text(error.localizedDescription)])
        }
        objectWillChange.send()
        if isSelected(name) { selectedProfile = "" }
        return nil
    }

    private func isSelected(_ name: String) -> Bool { storedProfile.lowercased() == name.lowercased() }

    /// A record left behind would make the next sync under this name upload its files as deleted.
    private func forgetSync(_ name: String) throws {
        let record = layout.syncState.appendingPathComponent("\(name).json")
        do { try FileManager.default.removeItem(at: record) } catch CocoaError.fileNoSuchFile {}
    }

    /// The sync name of the default settings folder.
    static let defaultSyncName = "default"

    /// The game version line is out of the way from the game's start to its settings push.
    public var showsVersionLine: Bool {
        !gameSessionActive || phase == .gameRunning(pid: nil)
    }

    /// What a launch is doing, shown in place of the version line; nil when nothing is under way.
    public var launchProgress: String? {
        switch phase {
        case .ready:
            switch loginStage {
            case .requested?, .verifying?: t("login.verifying")
            case .signingIn?: t("login.connecting")
            case nil, .failed?: recaptchaLoaded == nil ? t("login.verify_loading") : nil
            }
        case .loggingIn: t("login.connecting")
        case .gameRunning(pid: nil): t("login.starting")
        default: nil
        }
    }

    public var canLogin: Bool { phase == .ready }

    /// The game process exists (Wine reported its pid): only now may the launcher hide its window.
    public var gameProcessStarted: Bool {
        if case .gameRunning(pid: .some) = phase { true } else { false }
    }

    /// Where the pre-launch pull has left the launcher; a new sync folder starts over from each.
    private var isPreLaunchSyncState: Bool {
        switch phase {
        case .ready, .conflict(_, afterGame: false): true
        case .failed: syncFailedBeforeLogin
        default: false
        }
    }

    /// The page's `lock`: busy phases only. The page ignores `request_submit` while locked and
    /// disables its own fields while it submits, so the login itself never locks it.
    public var fieldsLocked: Bool {
        !(phase == .ready || phase == .loggingIn)
    }

    /// A login is under way: Launch stays disabled and the page dims its inputs.
    public var loginBusy: Bool {
        phase == .loggingIn || phase == .gameRunning(pid: nil) || loginInFlight || loginStage == .signingIn
    }

    public var primaryAction: PrimaryAction {
        switch phase {
        case .checkingRuntime, .installingRuntime: .preparing
        case .checkingUpdate: .checking
        case .awaitingInstall(let offer): .install(resume: offer.resume)
        case .patching: .pausePatch
        case .syncing: .syncing
        case .ready: loginBusy ? .loggingIn : .launch
        case .loggingIn: .loggingIn
        // Until the game process exists the card keeps Launch, disabled, under 正在啟動遊戲….
        case .gameRunning(pid: nil): .loggingIn
        case .gameRunning: .hideLauncher
        case .conflict: .none
        case .failed: .retry
        }
    }

    /// The core cannot pause a patch yet, so `pausePatch` stays disabled.
    public var primaryEnabled: Bool {
        switch primaryAction {
        case .install, .hideLauncher, .retry: true
        // The form's own validity does not gate it: the page marks bad fields when pressed, so a
        // press is never silently ignored. Without reCAPTCHA the notice under the fields says why.
        case .launch: recaptchaLoaded == true
        default: false
        }
    }

    /// Bumped on every `ready`: a reloaded page cancels the login of the page before it.
    public private(set) var pageGeneration = 0

    /// A fresh page: empty fields, and nothing it could still submit for the old one.
    public func pageReady(recaptchaLoaded loaded: Bool) {
        pageGone()
        recaptchaLoaded = loaded
    }

    /// The page crashed or started to reload: cancel its login, so a late reply cannot start the game,
    /// and forget its failure, so the new page's reCAPTCHA notice is not hidden behind it.
    public func pageGone() {
        pageGeneration += 1
        recaptchaLoaded = nil
        currentAttempt = nil
        loginStage = nil
    }

    /// The last `request_submit` id handed out; each Launch press gets the next one.
    private var lastAttempt = 0
    /// The attempt the page still owes an answer for; answers to any other are stale.
    public private(set) var currentAttempt: Int?

    /// Requested or verifying: a login belongs to the current profile and must not be pulled away.
    private var loginInFlight: Bool { loginStage == .requested || loginStage == .verifying }

    /// Reserves the login when Launch is pressed, before `request_submit` reaches the page, so a
    /// deep link arriving before `verifying` cannot switch the profile under it. Returns the attempt
    /// id to send with `request_submit`, or nil when Launch is not allowed now.
    @discardableResult
    public func requestLogin() -> Int? {
        guard primaryAction == .launch, recaptchaLoaded == true else { return nil }
        lastAttempt += 1
        currentAttempt = lastAttempt
        loginStage = .requested
        expire(attempt: lastAttempt, in: .requested, after: submitTimeout)
        return lastAttempt
    }

    /// `validity`: only the email is kept, for the account line and the next page's prefill.
    public func formChanged(email: String) {
        accountEmail = email
    }

    /// Launch pressed, the page has not said `verifying` yet.
    public var submitTimeout: Duration = .seconds(20)
    /// reCAPTCHA running, an image challenge included.
    public var verifyTimeout: Duration = .seconds(120)
    /// An attempt timed out: the host answers it with `login_result` ok false and this message,
    /// which ends the page's submitting state and keeps what the user typed.
    public var onLoginTimeout: ((Message) -> Void)?

    /// The game's server accepted the login of this email.
    public var onLoggedIn: ((String) -> Void)?

    /// The page started reCAPTCHA for this attempt.
    public func loginVerifying(attempt: Int) {
        guard attempt == currentAttempt, loginStage == .requested else { return }
        loginStage = .verifying
        expire(attempt: attempt, in: .verifying, after: verifyTimeout)
    }

    /// Gives the attempt up if it is still in `stage` after `timeout`; Launch and settings come back.
    private func expire(attempt: Int, in stage: LoginStage, after timeout: Duration) {
        Task { [weak self] in
            try? await Task.sleep(for: timeout)
            guard let self, currentAttempt == attempt, loginStage == stage else { return }
            let message = Message.key("login.verify_timeout")
            currentAttempt = nil
            loginStage = .failed(message)
            onLoginTimeout?(message)
        }
    }

    /// `submit_error`: the attempt ended in the page without a login; the page shows its own message.
    public func loginEnded(attempt: Int, message: Message?) {
        guard attempt == currentAttempt else { return }
        currentAttempt = nil
        loginStage = message.map { .failed($0) }
    }

    public var canChangeSettings: Bool {
        switch phase {
        case .ready: !loginInFlight
        case .failed: !pushPending
        case .awaitingInstall, .conflict(_, afterGame: false): true
        default: false
        }
    }

    /// The profile's folder syncs under its name; the default folder under `default`.
    public var syncSpec: SyncSpec? {
        guard !syncDir.isEmpty else { return nil }
        let name = profile ?? Self.defaultSyncName
        return SyncSpec(
            userPath: gameSettingsFolder.path,
            store: syncDir,
            profile: name,
            stateFile: layout.syncState.appendingPathComponent("\(name).json").path,
            machine: machine)
    }

    /// CLI arguments and `aetheryte://` URLs go to the core unparsed.
    public func start(arguments: [String]) {
        // A deep link while a flow runs would start a second one beside it (two pulls at once).
        guard !afterGameSyncPending, beginFlow(.checkingRuntime) else { return }
        started = true
        currentAttempt = nil
        self.arguments = arguments
        rearm()
        linkProfile = core.state().profile.map { $0.lowercased() == Self.defaultSyncName ? "" : $0 }
        prepareRuntime()
    }

    /// Brings the core back to CheckingUpdate with the original launch arguments.
    private func rearm() {
        syncFailedBeforeLogin = false
        core.dispatch(.reset)
        core.dispatch(.start(args: arguments))
    }

    private var started = false

    /// The launcher rests in these phases; any other belongs to a running flow.
    private var flowInFlight: Bool {
        guard started else { return false }
        switch phase {
        case .ready, .failed, .awaitingInstall, .conflict: return loginInFlight || syncCallInFlight
        default: return true
        }
    }

    /// The only way to start core work: refused while a flow runs, else busy in the caller's turn,
    /// before any Task exists, so a second entry in the same turn is refused too.
    private func beginFlow(_ busy: Phase) -> Bool {
        guard !flowInFlight else { return false }
        phase = busy
        return true
    }

    /// The game's settings are not pushed yet (a conflict, or a failed push): only resolve or
    /// Retry may act, so nothing can rearm the core and drop them.
    private var afterGameSyncPending: Bool {
        if case .conflict(_, afterGame: true) = phase { return true }
        return pushPending
    }

    /// Runs the whole preparation again: runtime, update check and patching, settings pull.
    private func restart() {
        guard !afterGameSyncPending, beginFlow(.checkingRuntime) else { return }
        rearm()
        prepareRuntime()
    }

    public func retry() {
        if pushPending {
            guard beginFlow(.syncing) else { return }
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
                phase = .failed(result.error ?? .key("runtime.wine_status"))
                return
            }
            // Saved, so installing Rosetta later does not download another Wine.
            if appDefaults.string(forKey: Self.archKey) == nil, status.recommended != arch {
                storedArch = status.recommended
                appDefaults.set(status.recommended.rawValue, forKey: Self.archKey)
                prepareRuntime()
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
                phase = .failed(.key("runtime.rosetta"))
            case .macosTooOld:
                phase = .failed(.key("runtime.arm_needs"))
            case .unsupportedHost:
                phase = .failed(.key("runtime.unsupported"))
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
            phase = .failed(Self.because("runtime.wine_failed", result.error))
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
        targetVersion = check.needsPatch
            ? check.patches?.last(where: { $0.repository == "game" })?.version : nil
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
        guard case .awaitingInstall = phase, beginFlow(.patching) else { return }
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
        targetVersion = nil
        return true
    }

    /// Leaves the core in CheckingUpdate so Retry can run the whole preparation again.
    private func updateFailed(kind: String, _ error: Message?) {
        let message = Self.because("patch.failed", error)
        core.dispatch(.fail(kind: kind, message: message.shown))
        rearm()
        phase = .failed(message)
    }

    /// Before login, so a conflict is settled before the OTP starts its clock.
    private func pullSettings() async {
        await startPull().value
    }

    /// Bumped by each pull; a pull or resolve from an older folder drops its result (defence only:
    /// the folder cannot change while a core sync call runs).
    private var syncGeneration = 0
    /// At most one core sync call at a time: each writes the profile files until it returns.
    private var syncCallInFlight = false
    /// The pull or resolve before login failed; Retry would run that folder's preparation again.
    private var syncFailedBeforeLogin = false

    /// The one rule for a new sync folder before login: everything tied to the old folder (conflict
    /// list, choices, failed pull or resolve) is dropped, then sync off -> Ready, else pull afresh.
    private func syncFolderChanged() {
        guard beginFlow(.syncing) else { return }
        syncFailedBeforeLogin = false
        startPull()
    }

    /// Enters `.syncing` before returning, so settings and resolve are locked from this turn on.
    @discardableResult
    private func startPull() -> Task<Void, Never> {
        guard !syncCallInFlight else {
            assertionFailure("a second core sync call would write the same profile files")
            return Task {}
        }
        syncGeneration += 1
        let generation = syncGeneration
        guard let spec = syncSpec else {
            phase = .ready
            return Task {}
        }
        phase = .syncing
        syncCallInFlight = true
        let core = core
        return Task {
            let result = await Self.background { core.syncPull(spec) }
            syncCallInFlight = false
            guard generation == syncGeneration else { return }
            applyPull(result)
        }
    }

    private func applyPull(_ result: SyncResult) {
        switch result.result {
        case .conflict(let conflict)?:
            phase = .conflict(conflict, afterGame: false)
        case _? where result.ok:
            phase = .ready
        default:
            syncFailedBeforeLogin = true
            phase = .failed(Self.because("sync.failed", result.error))
        }
    }

    /// Handles the web page's `submit_login`; returns the message for `login_result`.
    public func submitLogin(
        _ request: LoginRequest, attempt: Int
    ) async -> (ok: Bool, message: Message?) {
        guard attempt == currentAttempt, phase == .ready, loginStage == .verifying else {
            return (false, .key("runtime.not_ready"))
        }
        currentAttempt = nil
        guard FileManager.default.isReadableFile(atPath: gameExecutable.path) else {
            let message = Message.key("login.exe_missing", ["path": .text(gameExecutable.path)])
            loginStage = .failed(message)
            return (false, message)
        }
        phase = .loggingIn
        loginStage = .signingIn
        let generation = pageGeneration
        let core = core
        let response = await Self.background { core.login(request) }
        guard generation == pageGeneration else {
            // The page reloaded while signing in; its session is dropped and the new page starts over.
            phase = .ready
            return (false, nil)
        }
        guard response.ok, let session = response.session else {
            let message = response.error ?? .key("login.failed")
            loginStage = .failed(message)
            phase = .ready
            return (false, message)
        }
        loginStage = nil
        onLoggedIn?(accountEmail)
        core.dispatch(.submitLogin)
        core.dispatch(.loginSucceeded(
            sessionId: session.sessionId,
            remainSeconds: session.remainSeconds,
            subscriptionType: session.subscriptionType))

        let run = GameRunRequest(
            gameDir: gameDir,
            userPath: gameSettingsFolder.path,
            sessionId: session.sessionId,
            arch: arch,
            dataDir: dataDir.path,
            graphics: graphics)
        phase = .gameRunning(pid: nil)
        gameSessionActive = true
        Task { await runGame(run) }
        return (true, nil)
    }

    private func runGame(_ request: GameRunRequest) async {
        let core = core
        gameProblem = nil
        let result = await Self.background {
            core.runGame(request) { pid in
                // Record the PID before an immediate exit can finish this run.
                DispatchQueue.main.sync {
                    self.core.dispatch(.gameStarted(pid: pid))
                    self.gameStartedAt = Date()
                    self.phase = .gameRunning(pid: pid)
                }
            }
        }
        let playTime = gameStartedAt.map { Date().timeIntervalSince($0) } ?? 0
        gameStartedAt = nil
        if let code = result.exitCode {
            core.dispatch(.gameExited(exitCode: code))
            // Only a run that ends right away failed: the TC client quits normally with exit code 1.
            if playTime < minimumGameRun {
                gameProblem = .key("login.quick_exit", ["code": .text(String(code))])
            }
            await pushSettings()
        } else {
            gameSessionActive = false
            fail(kind: "runtime", Self.because("login.start_failed", result.error))
        }
    }

    private func pushSettings() async {
        pushPending = false
        guard let spec = syncSpec else { return finish() }
        phase = .syncing
        syncCallInFlight = true
        let core = core
        let result = await Self.background { core.syncPush(spec) }
        syncCallInFlight = false
        switch result.result {
        case .conflict(let conflict)?:
            phase = .conflict(conflict, afterGame: true)
            onAttention?(.key("sync.conflict"))
        case _? where result.ok:
            finish()
        default:
            pushPending = true
            fail(kind: "sync", Self.because("sync.failed", result.error), rearm: false)
        }
    }

    /// Applies the user's choice per conflicting file and pushes the merged settings.
    public func resolve(_ choices: [String: SyncSide], revision: String) {
        guard case .conflict(let conflict, let afterGame) = phase, conflict.revision == revision,
              let spec = syncSpec, beginFlow(.syncing) else { return }
        syncCallInFlight = true
        let generation = syncGeneration
        let core = core
        Task {
            let result = await Self.background { core.syncResolve(spec, revision: revision, choices: choices) }
            syncCallInFlight = false
            guard generation == syncGeneration else { return }
            switch result.result {
            case .conflict(let conflict)?:
                phase = .conflict(conflict, afterGame: afterGame)
            case _? where result.ok:
                if afterGame { finish() } else { phase = .ready }
            default:
                pushPending = afterGame
                let message = Self.because("sync.failed", result.error)
                if afterGame { fail(kind: "sync", message, rearm: false) } else {
                    syncFailedBeforeLogin = true
                    phase = .failed(message)
                }
            }
        }
    }

    private func finish() {
        core.dispatch(.syncFinished)
        rearm()
        // The version was checked right before this run; the next launch checks again.
        core.dispatch(.updateChecked(needsPatch: false))
        finishedRuns += 1
        gameSessionActive = false
        if let problem = gameProblem {
            gameProblem = nil
            // Quitting would hide that the game did not run; the launcher stays and says why.
            phase = .failed(problem)
            onAttention?(problem)
            return
        }
        phase = .ready
        onFinished?()
    }

    /// A failed push keeps the core in Error so `retry` returns it to Syncing.
    private func fail(kind: String, _ message: Message, rearm: Bool = true) {
        core.dispatch(.fail(kind: kind, message: message.shown))
        if rearm { self.rearm() }
        phase = .failed(message)
        finishedRuns += 1
        onAttention?(message)
    }

    /// A failure that ends with its reason.
    private static func because(_ key: String, _ error: Message?) -> Message {
        .key(key, ["error": error ?? .key("common.unknown_error")])
    }

    private static func background<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async { continuation.resume(returning: work()) }
        }
    }
}
