import AetheryteKit
import AppKit
import SwiftUI

/// The Settings scene (⌘,): changes apply at once, with no save button.
struct SettingsView: View {
    @ObservedObject var controller: LaunchController
    let updates: UpdateModel
    @EnvironmentObject private var accounts: AccountsModel
    @State private var tab = "game"

    var body: some View {
        TabView(selection: $tab) {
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

private struct AccountSettings: View {
    let accounts: AccountsModel
    @ObservedObject var list: AccountList
    /// The email typed into the login page, offered for a new account.
    let email: String
    @State private var editing: AccountSheet.Target?
    @State private var removing: Account?

    var body: some View {
        Form {
            Section {
                if list.here.isEmpty {
                    Text("還沒有帳號。新增帳號後，就能在登入區切換，也能儲存密碼。")
                        .foregroundStyle(.secondary)
                }
                // A plain row: inside LabeledContent both buttons act as one, and 移除 ran 編輯.
                ForEach(list.here) { account in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(account.label)
                            Text("\(account.email) · \(account.savedPassword ? "已儲存密碼" : "未儲存密碼")")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button("編輯…") { editing = .edit(account) }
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
            if let failure = accounts.failure {
                Section {
                    Label(failure, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red)
                }
            }
        }
        .formStyle(.grouped)
        .sheet(item: $editing) { target in
            AccountSheet(target: target) { name, email, remember, password in
                accounts.failure = nil
                Task { await accounts.save(id: target.id, name: name, email: email, remember: remember, password: password) }
            }
        }
        .confirmationDialog(
            "移除帳號？", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            presenting: removing
        ) { account in
            Button("移除", role: .destructive) { Task { await accounts.remove(account.id) } }
        } message: { account in
            Text("「\(account.label)」和它儲存的密碼都會從這台 Mac 移除。")
        }
        .onAppear { takeAddRequest() }
        .onChange(of: accounts.request) { takeAddRequest() }
    }

    private func takeAddRequest() {
        guard accounts.request == .add else { return }
        accounts.request = nil
        editing = .add(email: list.selected == nil ? email : "")
    }
}

/// 新增帳號 or 編輯帳號. An empty password keeps the saved one; 儲存密碼 off forgets it.
private struct AccountSheet: View {
    enum Target: Identifiable {
        case add(email: String)
        case edit(Account)

        var id: String? { if case .edit(let account) = self { account.id } else { nil } }
    }

    let target: Target
    let onSave: (String, String, Bool, String?) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var email = ""
    @State private var remember = true
    @State private var password = ""

    private var saved: Bool { if case .edit(let account) = target { account.savedPassword } else { false } }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(target.id == nil ? "新增帳號" : "編輯帳號").font(.headline)
            Form {
                TextField("名稱（選填）", text: $name)
                TextField("電子郵件", text: $email)
                    .textContentType(.username)
                Toggle("儲存密碼", isOn: $remember)
                SecureField(saved ? "新密碼（留空表示不變更）" : "密碼", text: $password)
                    .textContentType(.password)
                    .disabled(!remember)
            }
            Text("密碼存在這台 Mac 的鑰匙圈，選這個帳號時自動填入。")
                .font(.caption).foregroundStyle(.secondary)
            HStack {
                Spacer()
                Button("取消", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(target.id == nil ? "新增" : "儲存") {
                    onSave(name, email, remember, password.isEmpty ? nil : password)
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(!email.contains("@"))
            }
        }
        .padding(20)
        .frame(width: 380)
        .onAppear {
            switch target {
            case .add(let typed):
                email = typed
            case .edit(let account):
                name = account.name
                email = account.email
                remember = account.savedPassword
            }
        }
    }
}

private struct GameSettings: View {
    @ObservedObject var controller: LaunchController
    @State private var creatingProfile = false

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
                    Picker("設定檔", selection: profileSelection) {
                        Text("預設").tag("")
                        ForEach(profileNames, id: \.self) { Text($0).tag($0) }
                        Divider()
                        Text("新增設定檔…").tag(Self.newProfileTag)
                    }
                    .labelsHidden()
                    .fixedSize()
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
        .disabled(!controller.canChangeSettings)
        .fixedSize(horizontal: false, vertical: true)
        .sheet(isPresented: $creatingProfile) {
            NewProfileSheet { controller.createProfile($0) }
        }
    }

    /// Picked like a profile, but opens the dialog instead; no folder can have this name.
    private static let newProfileTag = "\u{0}new"

    /// The profiles on disk, plus a link's profile whose folder the game has not created yet.
    private var profileNames: [String] {
        var names = controller.profiles()
        if let current = controller.profile, !names.contains(current) { names.append(current) }
        return names
    }

    private var profileSelection: Binding<String> {
        Binding {
            controller.profile ?? ""
        } set: { tag in
            if tag == Self.newProfileTag { creatingProfile = true } else { controller.selectedProfile = tag }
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

/// 新增設定檔: the name becomes the folder under ~/.aetheryte/profiles.
private struct NewProfileSheet: View {
    /// Creates and selects the profile; returns why the name is refused.
    let create: (String) -> String?
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var problem: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("新增設定檔").font(.headline)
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
                .foregroundStyle(problem == nil ? AnyShapeStyle(.secondary) : AnyShapeStyle(.red))
            HStack {
                Spacer()
                Button("取消", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("建立", action: submit)
                    .keyboardShortcut(.defaultAction)
                    .disabled(name.isEmpty)
            }
        }
        .padding(20)
        .frame(width: 340)
    }

    private func submit() {
        guard !name.isEmpty else { return }
        if let refused = create(name) { problem = refused } else { dismiss() }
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
                                    Text(detail).font(.caption).foregroundStyle(.secondary)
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
        .fixedSize(horizontal: false, vertical: true)
    }
}

private struct Footnote: View {
    let text: String

    var body: some View {
        Text(text).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
    }
}

/// An ⓘ that shows a longer explanation in a popover, so the form keeps one line per row.
private struct InfoButton: View {
    let text: String
    @State private var shown = false

    var body: some View {
        Button { shown.toggle() } label: {
            Image(systemName: "info.circle").foregroundStyle(.secondary)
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

    var body: some View {
        HStack {
            Text(path.isEmpty ? placeholder : path)
                .lineLimit(1)
                .truncationMode(.middle)
                .foregroundStyle(path.isEmpty ? .secondary : .primary)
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
