import AetheryteKit
import AppKit
import SwiftUI

/// Account menu, login fields or progress, version line, then Launch and its ⋯ menu.
struct LoginPanel: View {
    static let width: CGFloat = 360
    @ObservedObject var controller: LaunchController
    @EnvironmentObject private var accounts: AccountsModel
    @EnvironmentObject private var themes: ThemeModel
    @Environment(\.look) private var look
    @Environment(\.controlActiveState) private var windowState
    let hideLauncher: () -> Void
    @State private var webHeight: CGFloat = 118
    @State private var submitAttempt: Int?
    @State private var settingsFolderMissing = false

    var body: some View {
        VStack(spacing: 12) {
            AccountMenu(
                email: controller.accountEmail, accounts: accounts, list: accounts.list,
                enabled: controller.canChangeSettings)
            if case .conflict(let files, _) = controller.phase {
                ConflictView(files: files) { controller.resolve($0) }
            } else {
                form
                PhaseView(controller: controller)
                VStack(spacing: 12) {
                    if controller.showsVersionLine {
                        VersionLine(controller: controller)
                    }
                    actions
                }
                .background(alignment: .top) { scene }
                // Behind the fields, which cover its top in a low window.
                .zIndex(-1)
            }
        }
        .padding(16)
        .frame(maxHeight: .infinity)
        .alert(t("login.settings_folder_missing"), isPresented: $settingsFolderMissing) {} message: {
            Text("\(t("login.settings_folder_hint"))\n\(controller.gameSettingsFolder.path)")
        }
        .alert(
            t("unlock.failed_title"), isPresented: Binding(get: { accounts.unlockNotice != nil }, set: { if !$0 { accounts.unlockNotice = nil } })
        ) {} message: {
            Text(accounts.unlockNotice?.shown ?? "")
        }
        .onChange(of: announcement) { _, text in
            if let text { AccessibilityNotification.Announcement(text).post() }
        }
        .background(
            RoundedRectangle(cornerRadius: Theme.cardRadius)
                .fill(look.card ?? Color(nsColor: .quaternarySystemFill))
                .strokeBorder(look.frame ?? Color(nsColor: .separatorColor), lineWidth: look.frameWidth))
    }

    /// What VoiceOver hears when the panel changes state; progress values stay on the bar itself.
    private var announcement: String? {
        switch controller.phase {
        case .checkingRuntime: t("runtime.checking")
        case .installingRuntime: t("runtime.wine_downloading")
        case .checkingUpdate: t("patch.checking")
        case .awaitingInstall: t("patch.not_installed")
        case .patching: t("patch.updating")
        case .syncing: t("sync.running")
        case .loggingIn: t("login.connecting")
        case .gameRunning(pid: nil): t("login.starting")
        case .gameRunning: t("running.title")
        case .conflict: t("sync.conflict")
        case .failed(let message): message.shown
        case .ready:
            switch controller.loginStage {
            case .requested?, .verifying?: t("login.verifying")
            case .signingIn?: t("login.connecting")
            case .failed?: nil  // the page's role="alert" line reads it
            case nil: t("login.ready")
            }
        }
    }

    /// The page stays loaded in every phase so the typed email survives; it only collapses.
    @ViewBuilder
    private var form: some View {
        let visible = formVisible
        if let webRoot = Bundle.main.resourceURL?.appendingPathComponent("web") {
            LoginWebView(
                controller: controller, accounts: accounts, webRoot: webRoot, theme: themes.current,
                language: Words.shared.language,
                locked: controller.fieldsLocked,
                submitAttempt: submitAttempt, height: $webHeight, onSubmitIntent: launch)
                .frame(height: visible ? webHeight : 0)
                // The page pads 3 px for the focus ring; this lines its fields up with the panel.
                .padding(.horizontal, -3)
                .opacity(visible ? (controller.loginBusy ? 0.55 : 1) : 0)
                .allowsHitTesting(visible)
                .accessibilityHidden(!visible)
        }
    }

    private var formVisible: Bool {
        controller.phase == .ready || controller.phase == .loggingIn || controller.phase == .gameRunning(pid: nil)
    }

    /// A festival's scene from edge to edge of the card, standing on the version line or the button.
    @ViewBuilder
    private var scene: some View {
        let scale = Self.width / 320, height = 92 * scale
        if formVisible, let art = themes.current?.art,
            let image = LineArt.image(
                art.scene, box: CGSize(width: 320, height: 92), pad: 0, scale: scale, line: 1.2) {
            Image(nsImage: image)
                .renderingMode(.template)
                .foregroundStyle(look.link)
                .opacity(0.34)
                .frame(width: Self.width, height: height)
                .offset(y: -height - (controller.showsVersionLine ? 0 : 4))
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }

    private var actions: some View {
        HStack(spacing: 6) {
            primaryButton
            Menu {
                Button(t("login.open_game_folder")) { reveal(URL(fileURLWithPath: controller.gameDir)) }
                    .disabled(controller.gameDir.isEmpty)
                Button(t("login.open_settings_folder")) { openSettingsFolder() }
            } label: {
                // As text it is a full line tall; a bare symbol makes this button shorter than Launch.
                Text(Image(systemName: "ellipsis"))
            }
            .menuIndicator(.hidden)
            .fixedSize()
            .help(t("login.more"))
            .accessibilityLabel(t("login.more"))
            .modifier(PanelButton(prominent: false))
        }
    }

    private var primaryButton: some View {
        let action = controller.primaryAction
        // Every role shares the Launch button's style; only the label and enabled state change.
        let unlock = action == .launch || action == .loggingIn ? accounts.launchUnlock : nil
        return Button(action: primary) {
            HStack(spacing: 6) {
                if let unlock { Image(systemName: unlock == .touchID ? "touchid" : "lock.fill") }
                Text(label(action)).fontWeight(.semibold)
            }
            .frame(maxWidth: .infinity)
            .foregroundStyle(labelColor)
        }
        .disabled(!controller.primaryEnabled)
        .keyboardShortcut(action == .launch ? .defaultAction : nil)
        .modifier(PanelButton(prominent: true))
    }

    /// macOS drops the accent fill in a background window, where white text would vanish.
    private var labelColor: Color {
        guard controller.primaryEnabled else { return look.secondary }
        return windowState == .inactive ? .primary : look.onAccent
    }

    private func label(_ action: LaunchController.PrimaryAction) -> String {
        switch action {
        case .preparing: t("login.preparing")
        case .checking: t("update.checking")
        case .install(let resume): resume ? t("patch.install_resume") : t("patch.install")
        case .pausePatch: t("patch.pause")
        case .launch: t("login.start")
        case .loggingIn: t("login.start")  // disabled; the version line says what is happening
        case .hideLauncher: t("running.hide")
        case .syncing: t("sync.running_short")
        case .retry: t("common.retry")
        case .none: ""
        }
    }

    private func primary() {
        switch controller.primaryAction {
        case .launch: launch()
        case .install: controller.installGame()
        case .hideLauncher: hideLauncher()
        case .retry: controller.retry()
        default: break
        }
    }

    /// Asks the page to validate and submit; it marks bad fields itself. A locked account unlocks
    /// first, before the login is reserved, so the system prompt never races the submit timeout.
    private func launch() {
        guard controller.primaryAction == .launch, controller.primaryEnabled else { return }
        Task {
            guard await accounts.unlockForLaunch(), let attempt = controller.requestLogin() else { return }
            submitAttempt = attempt
        }
    }

    /// Opens the game's settings folder as it is; a missing one is reported, never created.
    private func openSettingsFolder() {
        let folder = controller.gameSettingsFolder
        if FileManager.default.fileExists(atPath: folder.path) {
            NSWorkspace.shared.open(folder)
        } else {
            settingsFolderMissing = true
        }
    }

    /// Opens the folder, or the nearest parent that exists.
    private func reveal(_ url: URL) {
        var folder = url
        while !FileManager.default.fileExists(atPath: folder.path), folder.pathComponents.count > 1 {
            folder.deleteLastPathComponent()
        }
        NSWorkspace.shared.open(folder)
    }
}

/// `.borderedProminent` on macOS 15, Liquid Glass on macOS 26; one rounded shape for every role.
private struct PanelButton: ViewModifier {
    let prominent: Bool

    func body(content: Content) -> some View {
        shaped(content).buttonBorderShape(.roundedRectangle(radius: Theme.glass ? 10 : 6))
    }

    @ViewBuilder
    private func shaped(_ content: Content) -> some View {
        if #available(macOS 26, *) {
            if prominent {
                content.buttonStyle(.glassProminent).controlSize(.extraLarge)
            } else {
                content.buttonStyle(.glass).controlSize(.extraLarge)
            }
        } else if prominent {
            content.buttonStyle(.borderedProminent).controlSize(.extraLarge)
        } else {
            content.buttonStyle(.bordered).controlSize(.extraLarge)
        }
    }
}

/// The picked account, else the email typed into the page; the menu switches and manages them.
private struct AccountMenu: View {
    let email: String
    let accounts: AccountsModel
    @ObservedObject var list: AccountList
    let enabled: Bool
    @Environment(\.openSettings) private var openSettings

    private var label: String { list.selected?.label ?? email }

    var body: some View {
        Menu {
            ForEach(list.here) { account in
                Toggle(account.label, isOn: Binding(
                    get: { list.selectedID == account.id },
                    set: { if $0 { accounts.pick(account.id) } }))
            }
            if !list.here.isEmpty { Divider() }
            Button(t("account.add_more")) {
                accounts.request = .add
                openSettings()
            }
            Button(t("account.manage")) {
                accounts.request = .manage
                openSettings()
            }
        } label: {
            HStack(spacing: 10) {
                ZStack {
                    Circle().fill(Theme.avatar)
                    if let initial = label.first {
                        Text(String(initial).uppercased()).font(.system(size: 13, weight: .semibold))
                    } else {
                        Image(systemName: "person.fill").font(.system(size: 14))
                    }
                }
                .foregroundStyle(.white)
                .frame(width: 34, height: 34)
                VStack(alignment: .leading, spacing: 1) {
                    Text(label.isEmpty ? t("login.no_account") : label)
                        .font(.system(size: 13, weight: .semibold))
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text(t("region.taiwan")).font(.caption).secondaryText()
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.up.chevron.down").font(.caption).secondaryText()
            }
            .contentShape(Rectangle())
            // One element: otherwise each part of the card becomes its own unnamed menu button.
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(t("account.title"))
            .accessibilityValue(label.isEmpty ? t("login.no_account") : label)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .disabled(!enabled)
    }
}

/// Progress, running time or failure, vertically centred where the fields would be.
private struct PhaseView: View {
    @ObservedObject var controller: LaunchController

    var body: some View {
        switch controller.phase {
        case .ready, .loggingIn, .gameRunning(pid: nil):
            VStack {
                LoginStatus(controller: controller)
                Spacer(minLength: 0)
            }
            .frame(maxHeight: .infinity)
        case .checkingRuntime:
            ProgressBlock(title: t("runtime.checking"))
        case .installingRuntime:
            let p = controller.progress
            ProgressBlock(
                title: runtimeStage(p?.stage), done: p?.downloaded, total: p?.total)
        case .checkingUpdate:
            ProgressBlock(title: t("patch.checking"))
        case .patching:
            let p = controller.patchProgress
            ProgressBlock(
                title: patchTitle(p), done: p?.downloaded, total: p?.total,
                speed: p?.bytesPerSecond, eta: p?.etaSeconds)
        case .syncing:
            ProgressBlock(title: t("sync.running"))
        case .awaitingInstall(let offer):
            CenteredMessage(
                icon: "arrow.down.circle", color: .accentColor,
                text: t(
                    offer.resume ? "patch.install_offer_resume" : "patch.install_offer",
                    [
                        "folder": controller.gameDir, "download": sizeText(offer.downloadBytes),
                        "size": sizeText(offer.installedBytes),
                    ]))
        case .gameRunning(let pid):
            RunningView(pid: pid, startedAt: controller.gameStartedAt, email: controller.accountEmail, syncs: controller.syncSpec != nil)
        case .failed(let message):
            CenteredMessage(icon: "exclamationmark.triangle.fill", color: .orange, text: message.shown)
        case .conflict:
            EmptyView()
        }
    }

    private func runtimeStage(_ stage: String?) -> String {
        switch stage {
        case "extracting": t("runtime.wine_unpacking")
        case "booting_prefix": t("runtime.wine_prefix")
        default: t("runtime.wine_downloading")
        }
    }

    private func patchTitle(_ p: PatchProgress?) -> String {
        guard let p, let index = p.index, let count = p.count else { return t("patch.updating") }
        let place = ["n": String(index + 1), "total": String(count)]
        return p.stage == "applying"
            ? t("patch.applying", place)
            : t("patch.file", place.merging(["progress": t("patch.updating")]) { $1 })
    }
}

/// 安全驗證 → 登入伺服器, and reCAPTCHA load failures, under the fields.
private struct LoginStatus: View {
    @ObservedObject var controller: LaunchController

    var body: some View {
        // Progress goes on the version line and failures on the page; only this notice stays here.
        if controller.loginStage == nil, controller.recaptchaLoaded == false {
            Label(t("login.verify_missing"), systemImage: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
                .font(.caption)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct ProgressBlock: View {
    let title: String
    var done: Int64?
    var total: Int64?
    var speed: Int64?
    var eta: Int64?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title).font(.system(size: 13, weight: .semibold))
            if let done, let total, total > 0 {
                ProgressView(value: Double(done), total: Double(total))
                HStack {
                    Text("\(Int(Double(done) * 100 / Double(total)))% · \(sizeText(done)) / \(sizeText(total))")
                    Spacer()
                    Text(rate)
                }
                .font(.caption.monospacedDigit())
                .secondaryText()
            } else {
                ProgressView().progressViewStyle(.linear)
            }
        }
        .frame(maxHeight: .infinity)
        .accessibilityElement(children: .combine)
    }

    private var rate: String {
        var parts: [String] = []
        if let speed, speed > 0 { parts.append("\(sizeText(speed))/s") }
        if let eta { parts.append(leftText(eta)) }
        return parts.joined(separator: " · ")
    }
}

private struct CenteredMessage: View {
    let icon: String
    let color: Color
    let text: String

    var body: some View {
        VStack(spacing: 10) {
            Image(systemName: icon).font(.system(size: 28)).foregroundStyle(color)
            Text(text)
                .font(.system(size: 13))
                .multilineTextAlignment(.center)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

private struct RunningView: View {
    let pid: UInt32?
    let startedAt: Date?
    let email: String
    let syncs: Bool

    var body: some View {
        VStack(spacing: 4) {
            Image(systemName: "gamecontroller.fill")
                .font(.system(size: 22))
                .foregroundStyle(.green)
                .frame(width: 56, height: 56)
                .background(Circle().fill(Color.green.opacity(0.16)))
                .padding(.bottom, 8)
            Text(pid == nil ? t("login.starting") : t("running.title")).font(.system(size: 13, weight: .semibold))
            TimelineView(.periodic(from: .now, by: 1)) { context in
                Text(elapsed(context.date))
                    .font(.system(size: 26, weight: .semibold).monospacedDigit())
            }
            if let pid {
                Text([email, "PID \(String(pid))"].filter { !$0.isEmpty }.joined(separator: " · "))
                    .font(.caption.monospacedDigit())
                    .secondaryText()
            }
            Text(t(syncs ? "running.closes_sync" : "running.closes"))
                .multilineTextAlignment(.center)
                .font(.caption)
                .secondaryText()
                .padding(.top, 6)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func elapsed(_ now: Date) -> String {
        let secs = max(0, Int(now.timeIntervalSince(startedAt ?? now)))
        return String(format: "%02d:%02d:%02d", secs / 3600, secs / 60 % 60, secs % 60)
    }
}

/// 遊戲 x · 已是最新, or 遊戲 a → b while an update is due; the launcher version is in Settings.
private struct VersionLine: View {
    @ObservedObject var controller: LaunchController

    var body: some View {
        Group {
            if let progress = controller.launchProgress {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.mini)
                    Text(progress)
                }
            } else if let current = controller.gameVersion, let target = controller.targetVersion {
                Text(t("patch.version_change", ["from": current, "to": target]))
            } else if let version = controller.gameVersion {
                Text(t("patch.version_latest", ["version": version]))
            }
        }
        .font(.caption.monospacedDigit())
        .secondaryText()
        .help(t("update.where"))
    }
}

/// One row per differing file; a file changed on only one side starts on that side.
private struct ConflictView: View {
    let files: [ConflictFile]
    let apply: ([String: SyncSide]) -> Void
    @State private var choices: [String: SyncSide]

    init(files: [ConflictFile], apply: @escaping ([String: SyncSide]) -> Void) {
        self.files = files
        self.apply = apply
        var initial: [String: SyncSide] = [:]
        for file in files where file.localChanged != file.remoteChanged {
            initial[file.path] = file.localChanged ? .local : .remote
        }
        _choices = State(initialValue: initial)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label(t("sync.conflict_each"), systemImage: "exclamationmark.triangle.fill")
                .font(.system(size: 13, weight: .semibold))
                .symbolRenderingMode(.multicolor)
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(files, id: \.path) { file in
                        VStack(alignment: .leading, spacing: 4) {
                            Text(file.path).lineLimit(1).truncationMode(.head)
                            Text(change(file)).font(.caption).secondaryText()
                            Picker("", selection: binding(file.path)) {
                                Text(t("sync.this_computer")).tag(SyncSide?.some(.local))
                                Text(t("sync.folder")).tag(SyncSide?.some(.remote))
                            }
                            .pickerStyle(.segmented)
                            .labelsHidden()
                        }
                        Divider()
                    }
                }
            }
            Button(t("common.apply")) { apply(choices) }
                .keyboardShortcut(.defaultAction)
                .disabled(files.contains { choices[$0.path] == nil })
                .frame(maxWidth: .infinity)
                .modifier(PanelButton(prominent: true))
        }
        .frame(maxHeight: .infinity)
    }

    private func binding(_ path: String) -> Binding<SyncSide?> {
        Binding(get: { choices[path] }, set: { choices[path] = $0 })
    }

    private func change(_ file: ConflictFile) -> String {
        switch (file.localChanged, file.remoteChanged) {
        case (true, true): t("sync.both_changed")
        case (true, false): file.local == nil ? t("sync.here_deleted") : t("sync.here_changed")
        default: file.remote == nil ? t("sync.there_deleted") : t("sync.there_changed")
        }
    }
}

/// GB above one GiB, else MB, in binary units like the Windows and Linux apps.
func sizeText(_ bytes: Int64) -> String {
    let value = Double(bytes)
    return value >= 1_073_741_824
        ? String(format: "%.1f GB", value / 1_073_741_824)
        : String(format: "%.1f MB", value / 1_048_576)
}

@MainActor
func leftText(_ seconds: Int64) -> String {
    switch seconds {
    case ..<60: t("patch.left_soon")
    case ..<3600: t("patch.left_minutes", ["minutes": String((seconds + 59) / 60)])
    default: t("patch.left_hours", ["hours": String(seconds / 3600), "minutes": String(seconds % 3600 / 60)])
    }
}
