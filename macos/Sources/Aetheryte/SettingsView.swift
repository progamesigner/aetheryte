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
                .tabItem { Label("一般", systemImage: "paintpalette") }
                .tag("general")
            AccountSettings(accounts: accounts, list: accounts.list, email: controller.accountEmail)
                .tabItem { Label("帳號", systemImage: "person.2") }
                .tag("accounts")
            GameSettings(controller: controller)
                .tag("game")
                .tabItem { Label("遊戲", systemImage: "gamecontroller") }
            RuntimeSettings(controller: controller)
                .tabItem { Label("相容層", systemImage: "cube.transparent") }
                .tag("runtime")
            AboutSettings(updates: updates)
                .tabItem { Label("關於", systemImage: "info.circle") }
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
            section("一般主題", .general, columns: 3)
            section("遊戲主題", .game, columns: 4)
            section("節慶主題", .festival, columns: 5, note: "底色跟隨系統的淺色或深色。")
        }
        .formStyle(.grouped)
        .modifier(ThemedForm())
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
                    LineArt(
                        path: art.motif, size: CGSize(width: 24, height: 24),
                        color: Color(nsColor: NSColor(css: accent.link)))
                        .frame(height: 34)
                } else {
                    HStack(spacing: 0) {
                        ForEach(theme.swatch, id: \.self) { Color(nsColor: NSColor(css: $0)) }
                    }
                    .frame(height: 34)
                    .clipShape(RoundedRectangle(cornerRadius: 5))
                }
                Text(theme.name).font(.callout.weight(.medium))
                if theme.art == nil {
                    Text(theme.description).font(.caption).secondaryText()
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
        .accessibilityLabel(theme.name)
        .accessibilityHint(theme.description)
        .accessibilityAddTraits(picked ? .isSelected : [])
    }
}

/// A grouped form paints its own background over the theme's; themes with surfaces hide it.
private struct ThemedForm: ViewModifier {
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content.scrollContentBackground(look.window == nil ? .automatic : .hidden)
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
                    Text("還沒有帳號。新增帳號後，就能在登入區切換，也能儲存密碼。")
                        .secondaryText()
                }
                // A plain row: inside LabeledContent both buttons act as one, and 移除 ran 編輯.
                ForEach(list.here) { account in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(account.label)
                            Text(
                                "\(account.email) · \(account.savedPassword ? "已儲存密碼" : "未儲存密碼")"
                                    + (account.savedTotp ? " · 一次性密碼存在這台 Mac" : ""))
                                .font(.caption)
                                .secondaryText()
                        }
                        Spacer()
                        Menu("編輯") {
                            Button("編輯名稱與電子郵件…") { editing = .name(account) }
                            Button(account.savedPassword ? "更改密碼…" : "儲存密碼…") { editing = .password(account) }
                            Button(account.savedTotp ? "更新一次性密碼金鑰…" : "產生一次性密碼…") { editing = .totp(account) }
                        }
                        .fixedSize()
                        .accessibilityLabel("編輯 \(account.label)")
                        Button("移除…") { removing = account }
                            .accessibilityLabel("移除 \(account.label)")
                    }
                }
            } header: {
                HStack {
                    Text("台灣")
                    Spacer()
                    Button("新增帳號…") { editing = .add(email: list.selected == nil ? email : "") }
                }
            } footer: {
                Footnote(text: "密碼存在這台 Mac 的鑰匙圈，Aetheryte 的設定裡只有名稱和電子郵件。")
            }
            Section {
                let method = accounts.unlockMethod
                Toggle(
                    isOn: Binding(get: { accounts.unlockFirst }, set: { on in apply { await accounts.setUnlockFirst(on) } })
                ) {
                    Text(method == .password ? "按啟動遊戲時先輸入 Mac 的密碼確認" : "按啟動遊戲時先用 Touch ID 確認")
                    Text(
                        method == nil
                            ? "這台 Mac 沒有設定登入密碼，無法使用。"
                            : "用在同時儲存了密碼和一次性密碼的帳號：登入欄位會鎖住，按啟動遊戲並確認是你本人後，自動填入並直接登入。這些帳號的密碼和一次性密碼金鑰會用這台 Mac 的金鑰加密。")
                }
                .disabled(method == nil && !accounts.unlockFirst)
            }
            if let failure = accounts.failure {
                Section {
                    Label(failure, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red)
                }
            }
        }
        .formStyle(.grouped)
        .modifier(ThemedForm())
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
            "移除帳號？", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            presenting: removing
        ) { account in
            Button("移除", role: .destructive) { Task { await accounts.remove(account.id) } }
        } message: { account in
            Text("「\(account.label)」和它儲存的\(account.savedTotp ? "密碼、一次性密碼金鑰" : "密碼")都會從這台 Mac 移除。")
        }
        .confirmationDialog("解不開儲存的密碼", isPresented: $accounts.offersForget) {
            Button("關閉並移除", role: .destructive) { apply { await accounts.forgetSealed() } }
        } message: {
            Text("已加密的密碼和一次性密碼金鑰無法還原。可以關閉啟動遊戲時的確認，並移除這些資料，之後再重新儲存。帳號的名稱和電子郵件會保留。")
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
                Button("取消", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(confirm) {
                    onConfirm()
                    if !staysOpen { dismiss() }
                }
                .keyboardShortcut(.defaultAction)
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
            title: "新增帳號", confirm: "新增", ready: email.contains("@") && (!totp || preview(key) != nil),
            onConfirm: { onAdd(name, email, password, totp ? key : nil) }
        ) {
            Form {
                TextField("名稱（選填）", text: $name)
                TextField("電子郵件", text: $email)
                    .textContentType(.username)
                SecureField("密碼（選填）", text: $password)
                    .textContentType(.password)
            }
            Footnote(text: "填了密碼就會存在這台 Mac 的鑰匙圈，選這個帳號時自動填入。留空就不儲存。")
            // Turning it on asks first; only 開啟 in the risk sheet turns it on.
            Toggle(
                "讓 Aetheryte 產生一次性密碼",
                isOn: Binding(get: { totp }, set: { on in if on { askingRisk = true } else { totp = false } }))
            Footnote(text: "預設關閉。開啟後，密碼和一次性密碼都存在這台 Mac。")
            if totp { TotpKeyField(title: "金鑰（otpauth:// 連結或 Base32）", key: $key, preview: preview) }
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
            title: "編輯名稱與電子郵件", confirm: "儲存", ready: email.contains("@"),
            onConfirm: { onSave(name, email) }
        ) {
            Form {
                TextField("名稱（選填）", text: $name)
                TextField("電子郵件", text: $email)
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
            title: saved ? "更改密碼" : "儲存密碼", confirm: "儲存", ready: !password.isEmpty,
            remove: saved ? ("移除儲存的密碼", { onSave(nil) }) : nil,
            onConfirm: { onSave(password) }
        ) {
            Form {
                SecureField(saved ? "新密碼" : "密碼", text: $password)
                    .textContentType(.password)
            }
            Footnote(
                text: saved
                    ? "只更新這台 Mac 儲存的密碼，不會更改遊戲帳號本身的密碼。"
                    : "密碼存在這台 Mac 的鑰匙圈，選這個帳號時自動填入。")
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
                title: saved ? "更新一次性密碼金鑰" : "產生一次性密碼", confirm: "儲存", ready: preview(key) != nil,
                remove: saved ? ("移除金鑰", { onSave(nil) }) : nil,
                onConfirm: { onSave(key) }
            ) {
                TotpKeyField(
                    title: saved ? "新金鑰（otpauth:// 連結或 Base32）" : "金鑰（otpauth:// 連結或 Base32）", key: $key,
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
                    Text("目前的一次性密碼").font(.caption)
                    Text(preview(key)?.spaced ?? "").font(.title3.monospacedDigit().weight(.semibold))
                    Text("跟手機上的一樣嗎？").font(.caption).secondaryText()
                }
            }
        } else if !key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            Text("看不懂這個金鑰。請貼上 otpauth:// 連結或 Base32 金鑰。")
                .font(.caption).foregroundStyle(.red)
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
            title: "讓 Aetheryte 產生一次性密碼？", confirm: "開啟", ready: understood, staysOpen: staysOpen,
            onConfirm: onEnable
        ) {
            Text("一次性密碼原本在你的手機上，是登入的第二道關卡。開啟後，密碼和一次性密碼都會存在這台 Mac。能使用這台 Mac 帳號的人，就能直接登入你的遊戲帳號。")
                .fixedSize(horizontal: false, vertical: true)
            Text("只在你自己使用、有登入密碼的 Mac 上開啟。手機上的驗證器請保留，換電腦或重灌時還需要它。")
                .fixedSize(horizontal: false, vertical: true)
            Toggle("我了解風險", isOn: $understood)
                .toggleStyle(.checkbox)
        }
    }
}

private struct GameSettings: View {
    @ObservedObject var controller: LaunchController
    @State private var naming: ProfileNaming?
    @State private var deleting: String?
    @State private var deleteFailure: String?

    var body: some View {
        Form {
            Section {
                LabeledContent("遊戲資料夾") {
                    FolderField(path: controller.gameDir, placeholder: "尚未選擇") {
                        pickFolder("選擇包含 game 資料夾的 FINAL FANTASY XIV 目錄") { controller.gameDir = $0 }
                    }
                }
                LabeledContent {
                    HStack {
                        FolderField(path: controller.defaultUserFolder.path, placeholder: "") {
                            pickFolder("選擇沒有選設定檔時存放遊戲設定的資料夾") { controller.defaultUserDir = $0 }
                        }
                        if controller.defaultUserFolder != controller.standardUserFolder {
                            Button("還原預設") { controller.defaultUserDir = "" }
                        }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Text("預設設定檔位置")
                        InfoButton(text: "沒有選設定檔時，遊戲設定（FFXIV.cfg、角色設定、聊天記錄）存放的位置。")
                    }
                }
                LabeledContent {
                    // Disabled on its own, so the ⓘ in the label still explains the link.
                    Menu(controller.profile ?? "預設") {
                        Picker("設定檔", selection: profileSelection) {
                            Text("預設").tag("")
                            ForEach(controller.profiles(), id: \.self) { Text($0).tag($0) }
                        }
                        .pickerStyle(.inline)
                        .labelsHidden()
                        Divider()
                        Button("新增設定檔…") { naming = .new }
                        if !controller.profiles().isEmpty {
                            Menu("重新命名") {
                                ForEach(controller.profiles(), id: \.self) { name in
                                    Button("\(name)…") { naming = .rename(name) }
                                }
                            }
                            Menu("刪除") {
                                ForEach(controller.profiles(), id: \.self) { name in
                                    Button("\(name)…") { deleting = name }
                                }
                            }
                        }
                    }
                    .fixedSize()
                    .accessibilityLabel("設定檔")
                    .accessibilityValue(controller.profile ?? "預設")
                    .disabled(controller.linkProfile != nil)
                } label: {
                    HStack(spacing: 4) {
                        Text("設定檔")
                        InfoButton(text: profileInfo)
                    }
                }
            } header: {
                Text("遊戲")
            }
            Section {
                LabeledContent {
                    FolderField(path: controller.syncDir, placeholder: "不同步") {
                        pickFolder("選擇 iCloud Drive、Dropbox 等會在電腦之間同步的資料夾") {
                            controller.syncDir = $0
                        }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Text("同步資料夾")
                        InfoButton(text: "選擇 iCloud Drive、Dropbox 等會在電腦之間同步的資料夾。遊戲啟動前從這裡取回角色設定，結束後上傳；FFXIV.cfg 等本機設定不同步。")
                    }
                }
            } header: {
                Text("角色設定同步")
            } footer: {
                Footnote(text: syncFooter)
            }
        }
        .formStyle(.grouped)
        .modifier(ThemedForm())
        .disabled(!controller.canChangeSettings)
        .fixedSize(horizontal: false, vertical: true)
        .sheet(item: $naming) { naming in
            switch naming {
            case .new:
                ProfileNameSheet(title: "新增設定檔", action: "建立") { controller.createProfile($0) }
            case .rename(let old):
                ProfileNameSheet(title: "重新命名「\(old)」", action: "重新命名", note: renameNote, name: old) {
                    controller.renameProfile(old, to: $0)
                }
            }
        }
        .confirmationDialog(
            "刪除設定檔「\(deleting ?? "")」？",
            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), presenting: deleting
        ) { name in
            Button("刪除", role: .destructive) { deleteFailure = controller.deleteProfile(name) }
        } message: { _ in
            Text(deleteNote)
        }
        .alert(
            deleteFailure ?? "", isPresented: Binding(get: { deleteFailure != nil }, set: { if !$0 { deleteFailure = nil } })
        ) {}
    }

    private var renameNote: String {
        let links = "用舊名稱的連結或捷徑也要一起改。"
        return controller.syncDir.isEmpty ? links : links + "之後會用新名稱同步，其他電腦上的設定檔不會跟著改名。"
    }

    private var deleteNote: String {
        let local = "這台 Mac 上的按鍵、介面與角色設定、截圖和聊天記錄會移到垃圾桶。"
        return controller.syncDir.isEmpty ? local : local + "同步資料夾裡的資料會保留，之後新增同名的設定檔就會取回。"
    }

    private var profileSelection: Binding<String> {
        Binding {
            controller.profile ?? ""
        } set: {
            controller.selectedProfile = $0
        }
    }

    private var profileInfo: String {
        let about = "每個設定檔有自己的按鍵、介面與角色設定。也可以用 --profile main 或 aetheryte://launch?profile=main 指定，這時以指定的為準。"
        guard let link = controller.linkProfile else { return about }
        let name = link.isEmpty ? "預設" : link
        return "這次啟動由連結指定為「\(name)」，不會變更已儲存的選擇。" + about
    }

    private var syncFooter: String {
        let what = controller.profile.map { "在電腦之間同步設定檔「\($0)」。" } ?? "在電腦之間同步預設設定。"
        return controller.syncDir.isEmpty ? "選擇資料夾後，" + what : what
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
    let apply: (String) -> String?
    @Environment(\.dismiss) private var dismiss
    @State private var problem: String?
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(title).font(.headline)
            Form {
                TextField("名稱", text: $name)
                    .onChange(of: name) { _, new in
                        if new.count > 32 { name = String(new.prefix(32)) }
                        problem = nil
                    }
                    .onSubmit(submit)
            }
            Text(problem ?? "英數字、- 或 _，最多 32 字")
                .font(.caption)
                .foregroundStyle(problem == nil ? look.secondary : .red)
            if let note {
                Text(note)
                    .font(.caption)
                    .secondaryText()
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Spacer()
                Button("取消", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(action, action: submit)
                    .keyboardShortcut(.defaultAction)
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

    var body: some View {
        Form {
            Section {
                Picker(selection: $controller.arch) {
                    Text("x86_64（Rosetta）").tag(MacArch.x86_64Rosetta)
                    Text("ARM64EC + FEX（實驗性）").tag(MacArch.arm64Fex)
                } label: {
                    HStack(spacing: 4) {
                        Text("Wine 版本")
                        InfoButton(text: "變更後會重新檢查執行環境，需要時下載對應的 Wine 並重建 Wine Prefix。遊戲執行或更新時無法變更。")
                    }
                }
            } header: {
                Text("執行環境")
            } footer: {
                Footnote(text: "變更後會重新準備執行環境。")
            }
        }
        .formStyle(.grouped)
        .modifier(ThemedForm())
        .disabled(!controller.canChangeSettings)
        .fixedSize(horizontal: false, vertical: true)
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
                LabeledContent("啟動器版本") { Text(version).textSelection(.enabled) }
            }
            Section("更新") {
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
                        Text("啟動器更新")
                    }
                }
            }
        }
        .formStyle(.grouped)
        .modifier(ThemedForm())
        .fixedSize(horizontal: false, vertical: true)
    }
}

private struct Footnote: View {
    let text: String

    var body: some View {
        Text(text).font(.caption).secondaryText().fixedSize(horizontal: false, vertical: true)
    }
}

/// An ⓘ that shows a longer explanation in a popover, so the form keeps one line per row.
private struct InfoButton: View {
    let text: String
    @State private var shown = false

    var body: some View {
        Button { shown.toggle() } label: {
            Image(systemName: "info.circle").secondaryText()
        }
        .buttonStyle(.borderless)
        .help(text)
        .accessibilityLabel("說明")
        .popover(isPresented: $shown, arrowEdge: .bottom) {
            Text(text)
                .font(.callout)
                .fixedSize(horizontal: false, vertical: true)
                .frame(width: 280, alignment: .leading)
                .padding(12)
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
            Button("選擇…", action: choose)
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
