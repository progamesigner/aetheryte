import AetheryteKit
import AppKit
import SwiftUI

/// The Settings scene (⌘,): changes apply at once, with no save button.
struct SettingsView: View {
    @ObservedObject var controller: LaunchController
    let updates: UpdateModel
    @EnvironmentObject private var accounts: AccountsModel
    @State private var tab = "general"

    var body: some View {
        TabView(selection: $tab) {
            GeneralSettings()
                .tabItem { Label(t("settings.general"), systemImage: "paintpalette") }
                .tag("general")
            AccountSettings(accounts: accounts, list: accounts.list, email: controller.accountEmail)
                .tabItem { Label(t("account.title"), systemImage: "person.2") }
                .tag("accounts")
            GameSettings(controller: controller)
                .tag("game")
                .tabItem { Label(t("game.title"), systemImage: "gamecontroller") }
            RuntimeSettings(controller: controller)
                .tabItem { Label(t("runtime.title"), systemImage: "cube.transparent") }
                .tag("runtime")
            AboutSettings(updates: updates)
                .tabItem { Label(t("app.about"), systemImage: "info.circle") }
                .tag("about")
        }
        .frame(width: 560)
        .onAppear { followRequest() }
        .onChange(of: accounts.request) { followRequest() }
    }

    /// The account menu's 新增帳號… and 管理帳號… open Settings here; the add sheet takes the request.
    private func followRequest() {
        guard let request = accounts.request else { return }
        tab = "accounts"
        if request == .manage { accounts.request = nil }
    }
}

/// Every theme as a card; a pick recolours the whole launcher at once.
private struct GeneralSettings: View {
    @EnvironmentObject private var themes: ThemeModel

    var body: some View {
        Form {
            Section {
                Picker(
                    t("settings.language"),
                    selection: Binding(get: { Words.shared.saved }, set: { Words.shared.pick($0) })
                ) {
                    Text(t("settings.language_system")).tag("")
                    ForEach(Words.shared.languages) { Text($0.name).tag($0.tag) }
                }
            }
            section(t("theme.group_general"), .general, columns: 3)
            section(t("theme.group_game"), .game, columns: 4)
            section(t("theme.group_festival"), .festival, columns: 5, note: t("theme.festival_note"))
        }
        .modifier(ThemedForm())
        .modifier(FittedTab())
    }

    private func section(
        _ title: String, _ group: LauncherTheme.Group, columns: Int, note: String? = nil
    ) -> some View {
        Section {
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: columns), spacing: 8) {
                ForEach(themes.all.filter { $0.group == group }) { theme in
                    ThemeCard(theme: theme, picked: theme.id == themes.current?.id) { themes.pick(theme.id) }
                }
            }
        } header: {
            Text(title)
        } footer: {
            if let note { Footnote(text: note) }
        }
    }
}

private struct ThemeCard: View {
    let theme: LauncherTheme
    let picked: Bool
    let pick: () -> Void
    @Environment(\.look) private var look
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        Button(action: pick) {
            VStack(spacing: 6) {
                if let art = theme.art, let accent = theme.accent(dark: colorScheme == .dark) {
                    LineArt(path: art.motif, color: Color(css: accent.link))
                        .frame(height: 34)
                } else {
                    HStack(spacing: 0) {
                        ForEach(theme.swatch, id: \.self) { Color(css: $0) }
                    }
                    .frame(height: 34)
                    .clipShape(RoundedRectangle(cornerRadius: 5))
                }
                Text(t(theme.name)).font(.callout.weight(.medium))
                    .multilineTextAlignment(.center)
                if theme.art == nil {
                    Text(t(theme.description)).font(.caption).secondaryText()
                        .multilineTextAlignment(.center)
                }
            }
            .padding(8)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .overlay(
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(picked ? look.link : Color.primary.opacity(0.2), lineWidth: picked ? 2 : 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(t(theme.name))
        .accessibilityHint(t(theme.description))
        .accessibilityAddTraits(picked ? .isSelected : [])
    }
}

/// A grouped form paints its own background over the theme's; themes with surfaces hide it.
private struct ThemedForm: ViewModifier {
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .formStyle(.grouped)
            .scrollContentBackground(look.window == nil ? .automatic : .hidden)
    }
}

/// Sizes the window to a tab whose content can outgrow the screen, which scrolls past the limit.
private struct FittedTab: ViewModifier {
    func body(content: Content) -> some View {
        // Without its own height, a tab keeps the window as low as the shortest tab shown before it.
        content.frame(maxHeight: 600).fixedSize(horizontal: false, vertical: true)
    }
}

private struct AccountSettings: View {
    @ObservedObject var accounts: AccountsModel
    @ObservedObject var list: AccountList
    /// The email typed into the login page, offered for a new account.
    let email: String
    @State private var editing: AccountTask?
    @State private var removing: Account?

    var body: some View {
        Form {
            Section {
                if list.here.isEmpty {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(t("account.none"))
                        Text(t("account.none_about")).font(.caption).secondaryText()
                    }
                }
                // A plain row: inside LabeledContent both buttons act as one, and 移除 ran 編輯.
                ForEach(list.here) { account in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(account.label)
                            Text(
                                "\(account.email) · \(t(account.savedPassword ? "account.password_saved" : "account.password_unsaved"))"
                                    + (account.savedTotp ? t("totp.stored_note") : ""))
                                .font(.caption)
                                .secondaryText()
                        }
                        Spacer()
                        Menu(t("common.edit")) {
                            Button(t("account.edit") + "…") { editing = .name(account) }
                            Button(t(account.savedPassword ? "account.password_change" : "account.password_save") + "…") { editing = .password(account) }
                            Button(t(account.savedTotp ? "totp.key_update" : "totp.generate") + "…") { editing = .totp(account) }
                        }
                        .fixedSize()
                        .accessibilityLabel(t("common.edit_named", ["name": account.label]))
                        Button(t("common.remove_more")) { removing = account }
                            .accessibilityLabel(t("common.remove_named", ["name": account.label]))
                    }
                }
            } header: {
                HStack {
                    Text(t("region.taiwan"))
                    Spacer()
                    Button(t("account.add_more")) { editing = .add(email: list.selected == nil ? email : "") }
                }
            } footer: {
                Footnote(text: t("account.stored"))
            }
            Section {
                let method = accounts.unlockMethod
                Toggle(
                    isOn: Binding(get: { accounts.unlockFirst }, set: { on in apply { await accounts.setUnlockFirst(on) } })
                ) {
                    Text(method == .password ? t("unlock.switch_password") : t("unlock.switch"))
                    Text(
                        method == nil
                            ? t("unlock.not_set")
                            : t("unlock.about"))
                }
                .disabled(method == nil && !accounts.unlockFirst)
            }
            if let failure = accounts.failure {
                Section {
                    Label(failure.shown, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Theme.error)
                }
            }
        }
        .modifier(ThemedForm())
        .modifier(FittedTab())
        .sheet(item: $editing) { task in
            switch task {
            case .add(let email):
                AddAccountSheet(email: email, preview: accounts.previewTotp) { name, email, password, key in
                    apply { await accounts.add(name: name, email: email, password: password, totpKey: key) }
                }
            case .name(let account):
                NameSheet(account: account) { name, email in
                    apply { accounts.rename(account.id, name: name, email: email) }
                }
            case .password(let account):
                PasswordSheet(saved: account.savedPassword) { password in
                    apply { await accounts.setPassword(account.id, password) }
                }
            case .totp(let account):
                TotpSheet(saved: account.savedTotp, preview: accounts.previewTotp) { key in
                    apply { await accounts.setTotpKey(account.id, key) }
                }
            }
        }
        .confirmationDialog(
            t("account.remove_title"), isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            presenting: removing
        ) { account in
            Button(t("common.remove"), role: .destructive) { Task { await accounts.remove(account.id) } }
        } message: { account in
            Text(
                t(
                    account.savedTotp ? "account.remove_password_totp" : "account.remove_password",
                    ["name": account.label]))
        }
        .confirmationDialog(t("unlock.forget_title"), isPresented: $accounts.offersForget) {
            Button(t("unlock.forget_confirm"), role: .destructive) { apply { await accounts.forgetSealed() } }
        } message: {
            Text(t("unlock.forget"))
        }
        .onAppear { takeAddRequest() }
        .onChange(of: accounts.request) { takeAddRequest() }
    }

    private func apply(_ change: @escaping @MainActor () async -> Void) {
        accounts.failure = nil
        Task { await change() }
    }

    private func takeAddRequest() {
        guard accounts.request == .add else { return }
        accounts.request = nil
        editing = .add(email: list.selected == nil ? email : "")
    }
}

/// What the sheet over 帳號 does: adds an account, or changes one part of a saved one.
private enum AccountTask: Identifiable {
    case add(email: String)
    case name(Account)
    case password(Account)
    case totp(Account)

    var id: String {
        switch self {
        case .add: "add"
        case .name(let account): "name/\(account.id)"
        case .password(let account): "password/\(account.id)"
        case .totp(let account): "totp/\(account.id)"
        }
    }
}

/// A sheet's title and fields above its buttons; `remove` adds a destructive one on the left.
private struct AccountSheet<Fields: View>: View {
    let title: String
    let confirm: String
    let ready: Bool
    var remove: (title: String, action: () -> Void)?
    /// The confirm button leads to a next step in the same sheet.
    var staysOpen = false
    let onConfirm: () -> Void
    @ViewBuilder let fields: Fields
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(title).font(.headline)
            fields
            HStack {
                if let remove {
                    Button(remove.title, role: .destructive) {
                        remove.action()
                        dismiss()
                    }
                }
                Spacer()
                Button(t("common.cancel"), role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                DefaultButton(title: confirm) {
                    onConfirm()
                    if !staysOpen { dismiss() }
                }
                .disabled(!ready)
            }
        }
        .padding(20)
        .frame(width: 420)
    }
}

/// 新增帳號. A password filled in is saved; an empty one is not.
private struct AddAccountSheet: View {
    @State var email: String
    let preview: (String) -> OneTimeCode?
    let onAdd: (_ name: String, _ email: String, _ password: String, _ totpKey: String?) -> Void
    @State private var name = ""
    @State private var password = ""
    @State private var totp = false
    @State private var askingRisk = false
    @State private var key = ""

    var body: some View {
        AccountSheet(
            title: t("account.add"), confirm: t("common.add"), ready: email.contains("@") && (!totp || preview(key) != nil),
            onConfirm: { onAdd(name, email, password, totp ? key : nil) }
        ) {
            Form {
                TextField(t("account.name_optional"), text: $name)
                TextField(t("account.email"), text: $email)
                    .textContentType(.username)
                SecureField(t("account.password_optional"), text: $password)
                    .textContentType(.password)
            }
            Footnote(text: t("account.password_hint"))
            // Turning it on asks first; only 開啟 in the risk sheet turns it on.
            Toggle(
                t("totp.enable"),
                isOn: Binding(get: { totp }, set: { on in if on { askingRisk = true } else { totp = false } }))
            Footnote(text: t("totp.off_about"))
            if totp { TotpKeyField(title: t("totp.key"), key: $key, preview: preview) }
        }
        .sheet(isPresented: $askingRisk) {
            TotpRiskSheet { totp = true }
        }
    }
}

private struct NameSheet: View {
    let onSave: (_ name: String, _ email: String) -> Void
    @State private var name: String
    @State private var email: String

    init(account: Account, onSave: @escaping (_ name: String, _ email: String) -> Void) {
        self.onSave = onSave
        _name = State(initialValue: account.name)
        _email = State(initialValue: account.email)
    }

    var body: some View {
        AccountSheet(
            title: t("account.edit"), confirm: t("common.save"), ready: email.contains("@"),
            onConfirm: { onSave(name, email) }
        ) {
            Form {
                TextField(t("account.name_optional"), text: $name)
                TextField(t("account.email"), text: $email)
                    .textContentType(.username)
            }
        }
    }
}

/// 更改密碼 or 儲存密碼; `onSave` gets nil to forget the saved one.
private struct PasswordSheet: View {
    let saved: Bool
    let onSave: (String?) -> Void
    @State private var password = ""

    var body: some View {
        AccountSheet(
            title: saved ? t("account.password_change") : t("account.password_save"), confirm: t("common.save"), ready: !password.isEmpty,
            remove: saved ? (t("account.password_remove"), { onSave(nil) }) : nil,
            onConfirm: { onSave(password) }
        ) {
            Form {
                SecureField(saved ? t("account.password_new") : t("account.password"), text: $password)
                    .textContentType(.password)
            }
            Footnote(
                text: saved
                    ? t("account.password_change_about")
                    : t("account.password_autofill"))
        }
    }
}

/// Updates the saved key, or explains the risk before taking a first one; `onSave` gets nil to forget it.
private struct TotpSheet: View {
    let saved: Bool
    let preview: (String) -> OneTimeCode?
    let onSave: (String?) -> Void
    @State private var accepted = false
    @State private var key = ""

    var body: some View {
        if saved || accepted {
            AccountSheet(
                title: saved ? t("totp.key_update") : t("totp.generate"), confirm: t("common.save"), ready: preview(key) != nil,
                remove: saved ? (t("totp.key_remove"), { onSave(nil) }) : nil,
                onConfirm: { onSave(key) }
            ) {
                TotpKeyField(
                    title: saved ? t("totp.key_new") : t("totp.key"), key: $key,
                    preview: preview)
            }
        } else {
            TotpRiskSheet(staysOpen: true) { accepted = true }
        }
    }
}

/// The key field, with the code it gives now to compare with the phone's.
private struct TotpKeyField: View {
    let title: String
    @Binding var key: String
    let preview: (String) -> OneTimeCode?

    var body: some View {
        SecureField(title, text: $key)
        if preview(key) != nil {
            // Only this line redraws every second, so the key field keeps its focus.
            TimelineView(.periodic(from: .now, by: 1)) { _ in
                HStack(alignment: .firstTextBaseline) {
                    Text(t("login.otp_ready")).font(.caption)
                    Text(preview(key)?.spaced ?? "").font(.title3.monospacedDigit().weight(.semibold))
                    Text(t("totp.compare")).font(.caption).secondaryText()
                }
            }
        } else if !key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            Text(t("totp.key_bad"))
                .font(.caption).foregroundStyle(Theme.error)
        }
    }
}

/// What keeping the key on this Mac gives up; 開啟 stays disabled until 我了解風險 is checked.
private struct TotpRiskSheet: View {
    var staysOpen = false
    let onEnable: () -> Void
    @State private var understood = false

    var body: some View {
        AccountSheet(
            title: t("totp.enable_title"), confirm: t("common.turn_on"), ready: understood, staysOpen: staysOpen,
            onConfirm: onEnable
        ) {
            Text(t("totp.risk"))
                .fixedSize(horizontal: false, vertical: true)
            Text(t("totp.risk_advice"))
                .fixedSize(horizontal: false, vertical: true)
            Toggle(t("totp.understood"), isOn: $understood)
                .toggleStyle(.checkbox)
        }
    }
}

private struct GameSettings: View {
    @ObservedObject var controller: LaunchController
    @State private var naming: ProfileNaming?
    @State private var deleting: String?
    @State private var deleteFailure: Message?

    var body: some View {
        Form {
            Section {
                LabeledContent(t("game.folder")) {
                    FolderField(path: controller.gameDir, placeholder: t("common.none_chosen")) {
                        pickFolder(t("game.folder_pick")) { controller.gameDir = $0 }
                    }
                }
                LabeledContent {
                    HStack {
                        FolderField(path: controller.defaultUserFolder.path, placeholder: "") {
                            pickFolder(t("userdir.pick")) { controller.defaultUserDir = $0 }
                        }
                        if controller.defaultUserFolder != controller.standardUserFolder {
                            Button(t("common.restore_default")) { controller.defaultUserDir = "" }
                        }
                    }
                } label: {
                    InfoLabel(title: t("userdir.title"), text: t("userdir.about"))
                }
                LabeledContent {
                    // Disabled on its own, so the ⓘ in the label still explains the link.
                    Menu(controller.profile ?? t("common.default")) {
                        let profiles = controller.profiles()
                        Picker(t("profile.title"), selection: profileSelection) {
                            Text(t("common.default")).tag("")
                            ForEach(profiles, id: \.self) { Text($0).tag($0) }
                        }
                        .pickerStyle(.inline)
                        .labelsHidden()
                        Divider()
                        Button(t("profile.new_more")) { naming = .new }
                        if !profiles.isEmpty {
                            Menu(t("common.rename")) {
                                ForEach(profiles, id: \.self) { name in
                                    Button("\(name)…") { naming = .rename(name) }
                                }
                            }
                            Menu(t("common.delete")) {
                                ForEach(profiles, id: \.self) { name in
                                    Button("\(name)…") { deleting = name }
                                }
                            }
                        }
                    }
                    .fixedSize()
                    .accessibilityLabel(t("profile.title"))
                    .accessibilityValue(controller.profile ?? t("common.default"))
                    .disabled(controller.linkProfile != nil)
                } label: {
                    InfoLabel(title: t("profile.title"), text: profileInfo)
                }
            } header: {
                Text(t("game.title"))
            }
            Section {
                LabeledContent {
                    FolderField(path: controller.syncDir, placeholder: t("syncset.off")) {
                        pickFolder(t("syncset.pick")) {
                            controller.syncDir = $0
                        }
                    }
                } label: {
                    InfoLabel(title: t("sync.folder"), text: t("syncset.about"))
                }
            } header: {
                Text(t("syncset.title"))
            } footer: {
                Footnote(text: syncFooter)
            }
        }
        .modifier(ThemedForm())
        .disabled(!controller.canChangeSettings)
        .fixedSize(horizontal: false, vertical: true)
        .sheet(item: $naming) { naming in
            switch naming {
            case .new:
                ProfileNameSheet(title: t("profile.new"), action: t("common.create")) { controller.createProfile($0) }
            case .rename(let old):
                ProfileNameSheet(title: t("profile.rename_title", ["name": old]), action: t("common.rename"), note: renameNote, name: old) {
                    controller.renameProfile(old, to: $0)
                }
            }
        }
        .confirmationDialog(
            t("profile.delete_title", ["name": deleting ?? ""]),
            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), presenting: deleting
        ) { name in
            Button(t("common.delete"), role: .destructive) { deleteFailure = controller.deleteProfile(name) }
        } message: { _ in
            Text(deleteNote)
        }
        .alert(
            deleteFailure?.shown ?? "", isPresented: Binding(get: { deleteFailure != nil }, set: { if !$0 { deleteFailure = nil } })
        ) {}
    }

    private var renameNote: String {
        let links = t("profile.rename_links")
        return controller.syncDir.isEmpty ? links : sentences(links, t("profile.rename_sync"))
    }

    private var deleteNote: String {
        let local = t("profile.delete_about")
        return controller.syncDir.isEmpty ? local : sentences(local, t("profile.delete_sync"))
    }

    private var profileSelection: Binding<String> {
        Binding {
            controller.profile ?? ""
        } set: {
            controller.selectedProfile = $0
        }
    }

    private var profileInfo: String {
        let about = t("profile.about")
        guard let link = controller.linkProfile else { return about }
        let name = link.isEmpty ? t("common.default") : link
        return sentences(t("profile.from_link", ["name": name]), about)
    }

    private var syncFooter: String {
        controller.profile.map { t("syncset.profile", ["name": $0]) } ?? t("syncset.default")
    }
}

private enum ProfileNaming: Identifiable, Hashable {
    case new, rename(String)
    var id: Self { self }
}

/// 新增設定檔 and 重新命名: the name is the profile's folder name.
private struct ProfileNameSheet: View {
    let title: String
    let action: String
    var note: String?
    @State var name = ""
    /// Returns why the name is refused.
    let apply: (String) -> Message?
    @Environment(\.dismiss) private var dismiss
    @State private var problem: Message?
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(title).font(.headline)
            Form {
                TextField(t("common.name"), text: $name)
                    .onChange(of: name) { _, new in
                        if new.count > 32 { name = String(new.prefix(32)) }
                        problem = nil
                    }
                    .onSubmit(submit)
            }
            Text(problem?.shown ?? t("profile.name_rule"))
                .font(.caption)
                .foregroundStyle(problem == nil ? look.secondary : Theme.error)
            if let note { Footnote(text: note) }
            HStack {
                Spacer()
                Button(t("common.cancel"), role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                DefaultButton(title: action, action: submit)
                    .disabled(name.isEmpty)
            }
        }
        .padding(20)
        .frame(width: 340)
    }

    private func submit() {
        guard !name.isEmpty else { return }
        if let refused = apply(name) { problem = refused } else { dismiss() }
    }
}

private struct RuntimeSettings: View {
    @ObservedObject var controller: LaunchController
    @State private var confirmRebuild = false
    @State private var rebuilding = false
    @State private var toolStatus: Message?
    @State private var toolIsError = false

    private var frameLimits: [Int] {
        GraphicsSettings.frameLimits(
            refreshRates: NSScreen.screens.map(\.maximumFramesPerSecond), current: controller.graphics.frameLimit)
    }

    var body: some View {
        Form {
            Section {
                Picker(selection: $controller.arch) {
                    Text("x86_64（Rosetta）").tag(MacArch.x86_64Rosetta)
                    Text(t("runtime.experimental")).tag(MacArch.arm64Fex)
                } label: {
                    InfoLabel(title: t("runtime.wine_version"), text: t("runtime.change_about"))
                }
                .disabled(!controller.canChangeSettings || rebuilding)
            } header: {
                Text(t("runtime.title"))
            }
            Section {
                Picker(selection: $controller.graphics.frameLimit) {
                    Text(t("graphics.frame_none")).tag(0)
                    ForEach(frameLimits, id: \.self) { Text(verbatim: "\($0) FPS").tag($0) }
                } label: {
                    InfoLabel(title: t("graphics.frame_limit"), text: t("graphics.frame_about"))
                }
                Picker(selection: $controller.graphics.resolution) {
                    Text(t("graphics.resolution_wine")).tag(GraphicsSettings.Resolution?.none)
                    Text(t("graphics.resolution_standard")).tag(GraphicsSettings.Resolution?.some(.standard))
                    Text(t("graphics.resolution_metalfx")).tag(GraphicsSettings.Resolution?.some(.metalfx))
                    Text(t("graphics.resolution_retina")).tag(GraphicsSettings.Resolution?.some(.retina))
                } label: {
                    InfoLabel(title: t("graphics.resolution"), text: t("graphics.resolution_about"))
                }
                Toggle(isOn: $controller.graphics.hud) {
                    InfoLabel(title: t("graphics.hud"), text: t("graphics.hud_about"))
                }
                Toggle(isOn: $controller.graphics.gameMode) {
                    InfoLabel(title: t("graphics.game_mode"), text: t("graphics.game_mode_about"))
                }
                Toggle(isOn: $controller.graphics.leftCommandIsCtrl) {
                    InfoLabel(
                        title: t("graphics.command_left_is_ctrl"),
                        text: t("graphics.command_is_ctrl_about"))
                }
                Toggle(isOn: $controller.graphics.rightCommandIsCtrl) {
                    InfoLabel(
                        title: t("graphics.command_right_is_ctrl"),
                        text: t("graphics.command_is_ctrl_about"))
                }
                Toggle(isOn: $controller.graphics.leftOptionIsAlt) {
                    InfoLabel(
                        title: t("graphics.option_left_is_alt"),
                        text: t("graphics.option_is_alt_about"))
                }
                Toggle(isOn: $controller.graphics.rightOptionIsAlt) {
                    InfoLabel(
                        title: t("graphics.option_right_is_alt"),
                        text: t("graphics.option_is_alt_about"))
                }
            } header: {
                Text(t("graphics.title"))
            } footer: {
                Footnote(text: t("graphics.applies"))
            }
            Section {
                LabeledContent {
                    Button(t("runtime.winecfg")) {
                        toolStatus = nil
                        Task {
                            if let error = await controller.openWinecfg() {
                                toolIsError = true
                                toolStatus = error
                            }
                        }
                    }
                    .disabled(!controller.canChangeSettings || rebuilding)
                } label: {
                    InfoLabel(title: t("runtime.winecfg"), text: t("runtime.winecfg_about"))
                }
                LabeledContent {
                    Button(t("runtime.open_logs")) {
                        let logs = controller.logsDir
                        try? FileManager.default.createDirectory(at: logs, withIntermediateDirectories: true)
                        NSWorkspace.shared.open(logs)
                    }
                } label: {
                    InfoLabel(title: t("runtime.open_logs"), text: t("runtime.open_logs_about"))
                }
                LabeledContent {
                    HStack(spacing: 8) {
                        if rebuilding {
                            ProgressView().controlSize(.small)
                            Text(t("runtime.rebuilding")).font(.caption).secondaryText()
                        }
                        Button(t("runtime.rebuild_action"), role: .destructive) {
                            confirmRebuild = true
                        }
                        .disabled(!controller.canChangeSettings || rebuilding)
                    }
                } label: {
                    InfoLabel(title: t("runtime.rebuild_prefix"), text: t("runtime.rebuild_prefix_about"))
                }
                if let status = toolStatus {
                    Text(status.shown)
                        .font(.caption)
                        .foregroundStyle(toolIsError ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
                }
            } header: {
                Text(t("runtime.tools"))
            }
        }
        .modifier(ThemedForm())
        .fixedSize(horizontal: false, vertical: true)
        .alert(t("runtime.rebuild_confirm"), isPresented: $confirmRebuild) {
            Button(t("runtime.rebuild_action"), role: .destructive) {
                rebuilding = true
                toolStatus = nil
                Task {
                    let error = await controller.rebuildWinePrefix()
                    rebuilding = false
                    if let error {
                        toolIsError = true
                        toolStatus = error
                    } else {
                        toolIsError = false
                        toolStatus = .key("runtime.rebuilt")
                    }
                }
            }
            Button(t("common.cancel"), role: .cancel) {}
        } message: {
            Text(t("runtime.rebuild_confirm_about"))
        }
    }
}

private struct AboutSettings: View {
    @ObservedObject var updates: UpdateModel
    @Environment(\.openWindow) private var openWindow
    private var version: String { CoreBridge.version }

    var body: some View {
        Form {
            Section {
                HStack(spacing: 14) {
                    Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 56, height: 56)
                    Text("Aetheryte").font(.title2.bold())
                }
                LabeledContent(t("update.version")) { Text(version).textSelection(.enabled) }
            }
            Section(t("news.update")) {
                // Redrawn each minute so 今天 and 昨天 stay true while the window is open.
                TimelineView(.everyMinute) { context in
                    let status = UpdateStatus.describe(updates, now: context.date)
                    LabeledContent {
                        HStack(spacing: 12) {
                            VStack(alignment: .trailing, spacing: 2) {
                                Text(status.line)
                                if let detail = status.detail {
                                    Text(detail).font(.caption).secondaryText()
                                }
                            }
                            Button {
                                if status.opensUpdate {
                                    openWindow(id: "main")
                                    updates.presented = true
                                } else {
                                    Task { await updates.check() }
                                }
                            } label: {
                                HStack(spacing: 6) {
                                    if updates.checking { ProgressView().controlSize(.small) }
                                    Text(status.action)
                                }
                            }
                            .disabled(!status.actionEnabled)
                        }
                    } label: {
                        Text(t("update.title"))
                    }
                }
            }
            Section { LicenseList() }
        }
        .modifier(ThemedForm())
        .modifier(FittedTab())
    }
}

private struct Footnote: View {
    let text: String

    var body: some View {
        Text(text).font(.caption).secondaryText().fixedSize(horizontal: false, vertical: true)
    }
}

/// An ⓘ that shows a longer explanation in a popover, so the form keeps one line per row.
private struct InfoLabel: View {
    let title: String
    let text: String
    @State private var shown = false

    var body: some View {
        HStack(spacing: 4) {
            Text(title)
            Button { shown.toggle() } label: {
                Image(systemName: "info.circle").secondaryText()
            }
            .buttonStyle(.borderless)
            .controlLabel(t("common.help"), help: text)
            .popover(isPresented: $shown, arrowEdge: .bottom) {
                Text(text)
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(width: 280, alignment: .leading)
                    .padding(12)
            }
        }
    }
}

private struct FolderField: View {
    let path: String
    let placeholder: String
    let choose: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        HStack {
            Text(path.isEmpty ? placeholder : path)
                .lineLimit(1)
                .truncationMode(.middle)
                .foregroundStyle(path.isEmpty ? AnyShapeStyle(look.secondary) : AnyShapeStyle(.primary))
                .help(path)
            Button(t("common.choose"), action: choose)
        }
    }
}

private func pickFolder(_ message: String, _ chosen: (String) -> Void) {
    let panel = NSOpenPanel()
    panel.canChooseDirectories = true
    panel.canChooseFiles = false
    panel.canCreateDirectories = true
    panel.message = message
    if panel.runModal() == .OK, let url = panel.url {
        chosen(url.path)
    }
}
