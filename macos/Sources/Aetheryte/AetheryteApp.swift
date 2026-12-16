import AetheryteKit
import AppKit
import SwiftUI
import UserNotifications

@main
struct AetheryteApp: App {
    @StateObject private var controller: LaunchController
    @StateObject private var session = SessionWindow()

    init() {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let home = FileManager.default.homeDirectoryForCurrentUser
        let core: CoreAPI
        do {
            core = try CoreBridge()
        } catch {
            fatalError(error.localizedDescription)
        }
        let controller = LaunchController(
            core: core,
            dataDir: support.appendingPathComponent("Aetheryte"),
            profilesDir: home.appendingPathComponent(".aetheryte/profiles"),
            machine: Host.current().localizedName ?? ProcessInfo.processInfo.hostName)
        let session = SessionWindow()
        controller.onFinished = { NSApp.terminate(nil) }
        controller.onAttention = { message in
            session.show()
            Notifier.post(message)
        }
        controller.start(arguments: Array(CommandLine.arguments.dropFirst()))
        _controller = StateObject(wrappedValue: controller)
        _session = StateObject(wrappedValue: session)
    }

    var body: some Scene {
        Window("Aetheryte", id: "main") {
            ContentView(controller: controller)
                .frame(minWidth: 420, idealWidth: 460, minHeight: 560, idealHeight: 620)
                .background(WindowReader { session.window = $0 })
                .onOpenURL { url in controller.start(arguments: [url.absoluteString]) }
                .onChange(of: controller.phase) { _, phase in
                    if case .gameRunning = phase { session.hide() }
                }
        }
        .windowResizability(.contentSize)

        MenuBarExtra("Aetheryte", systemImage: "gamecontroller", isInserted: Binding(get: { session.hidden }, set: { if session.hidden != $0 { session.hidden = $0 } })) {
            Text(session.hidden && controller.phase == .syncing ? "正在同步角色設定…" : "遊戲執行中")
            Button("顯示 Aetheryte") { session.show() }
        }
    }
}

/// While the game runs the launcher lives in the menu bar only, without a window or Dock icon.
@MainActor
final class SessionWindow: ObservableObject {
    @Published var hidden = false
    weak var window: NSWindow?

    func hide() {
        window?.orderOut(nil)
        NSApp.setActivationPolicy(.accessory)
        hidden = true
    }

    func show() {
        NSApp.setActivationPolicy(.regular)
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate()
        hidden = false
    }
}

private struct WindowReader: NSViewRepresentable {
    let found: (NSWindow?) -> Void

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        DispatchQueue.main.async { found(view.window) }
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {}
}

/// Only failures and conflicts notify; a clean sync stays silent.
private enum Notifier {
    static func post(_ message: String) {
        let center = UNUserNotificationCenter.current()
        center.requestAuthorization(options: [.alert, .sound]) { granted, _ in
            guard granted else { return }
            let content = UNMutableNotificationContent()
            content.title = "Aetheryte"
            content.body = message
            center.add(UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
        }
    }
}

struct ContentView: View {
    @ObservedObject var controller: LaunchController

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section("遊戲") {
                    LabeledContent("遊戲目錄") {
                        FolderField(path: controller.gameDir, placeholder: "尚未選擇") {
                            pickFolder("選擇包含 game 資料夾的 FINAL FANTASY XIV 目錄") { controller.gameDir = $0 }
                        }
                    }
                    Picker("執行環境", selection: $controller.arch) {
                        Text("x86_64（Rosetta）").tag(MacArch.x86_64Rosetta)
                        Text("ARM64EC + FEX（實驗性）").tag(MacArch.arm64Fex)
                    }
                }
                Section {
                    LabeledContent("同步資料夾") {
                        FolderField(path: controller.syncDir, placeholder: "不同步") {
                            pickFolder("選擇 iCloud Drive、Dropbox 等會在電腦之間同步的資料夾") {
                                controller.syncDir = $0
                            }
                        }
                    }
                } header: {
                    Text("角色設定同步")
                } footer: {
                    Text(syncFooter).font(.caption).foregroundStyle(.secondary)
                }
                Section {
                    StatusRow(controller: controller)
                }
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
            .fixedSize(horizontal: false, vertical: true)
            .disabled(!controller.canChangeSettings)

            if case .conflict(let files, _) = controller.phase {
                ConflictView(files: files) { controller.resolve($0) }
            } else if let webRoot = Bundle.main.resourceURL?.appendingPathComponent("web") {
                LoginWebView(controller: controller, webRoot: webRoot)
                    .disabled(!controller.canLogin)
                    .opacity(controller.canLogin ? 1 : 0.5)
            }
        }
    }

    private var syncFooter: String {
        guard let profile = controller.profile else {
            return "只有指定 profile 時才同步，例如 --profile main 或 aetheryte://launch?profile=main。"
        }
        return controller.syncDir.isEmpty
            ? "Profile「\(profile)」：選擇同步資料夾後，遊戲啟動前取回、結束後上傳。"
            : "Profile「\(profile)」：遊戲啟動前取回、結束後上傳。FFXIV.cfg 等本機設定不同步。"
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
            Button("選擇…", action: choose)
        }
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
        Form {
            Section {
                ForEach(files, id: \.path) { file in
                    LabeledContent {
                        Picker("", selection: binding(file.path)) {
                            Text("這台電腦").tag(SyncSide?.some(.local))
                            Text("同步資料夾").tag(SyncSide?.some(.remote))
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .fixedSize()
                    } label: {
                        Text(file.path).lineLimit(1).truncationMode(.head)
                        Text(change(file)).font(.caption).foregroundStyle(.secondary)
                    }
                }
            } header: {
                Text("兩邊都改過角色設定，請逐一選擇要保留的版本")
            }
            Button("套用") { apply(choices) }
                .keyboardShortcut(.defaultAction)
                .disabled(files.contains { choices[$0.path] == nil })
        }
        .formStyle(.grouped)
    }

    private func binding(_ path: String) -> Binding<SyncSide?> {
        Binding(get: { choices[path] }, set: { choices[path] = $0 })
    }

    private func change(_ file: ConflictFile) -> String {
        switch (file.localChanged, file.remoteChanged) {
        case (true, true): "兩邊都改過"
        case (true, false): file.local == nil ? "這台電腦刪除了" : "這台電腦改過"
        default: file.remote == nil ? "其他電腦刪除了" : "其他電腦改過"
        }
    }
}

private struct StatusRow: View {
    @ObservedObject var controller: LaunchController

    var body: some View {
        switch controller.phase {
        case .checkingRuntime:
            Label("正在檢查執行環境…", systemImage: "hourglass")
        case .installingRuntime:
            VStack(alignment: .leading) {
                Text(stageText)
                if let p = controller.progress, let done = p.downloaded, let total = p.total, total > 0 {
                    ProgressView(value: Double(done), total: Double(total))
                    Text("\(done / 1_048_576) / \(total / 1_048_576) MB")
                        .font(.caption).foregroundStyle(.secondary)
                } else {
                    ProgressView().progressViewStyle(.linear)
                }
            }
        case .checkingUpdate:
            Label("正在確認遊戲版本…", systemImage: "hourglass")
        case .awaitingInstall(let offer):
            VStack(alignment: .leading) {
                Text("\(controller.gameDir) 還沒有安裝遊戲。\(offer.resume ? "繼續安裝" : "安裝")需要下載 \(sizeText(offer.downloadBytes))，安裝後約佔 \(sizeText(offer.installedBytes))。")
                Button(offer.resume ? "繼續安裝遊戲" : "安裝遊戲") { controller.installGame() }
                    .buttonStyle(.borderedProminent)
            }
        case .patching:
            VStack(alignment: .leading) {
                Text(patchText)
                if let p = controller.patchProgress, let done = p.downloaded, let total = p.total, total > 0 {
                    ProgressView(value: Double(done), total: Double(total))
                    Text(transferText(p, done: done, total: total))
                        .font(.caption).foregroundStyle(.secondary)
                } else {
                    ProgressView().progressViewStyle(.linear)
                }
            }
        case .syncing:
            Label("正在同步角色設定…", systemImage: "arrow.triangle.2.circlepath")
        case .ready:
            Label(
                controller.gameVersion.map { "準備就緒，請登入（遊戲版本 \($0)）" } ?? "準備就緒，請登入",
                systemImage: "checkmark.circle")
        case .loggingIn:
            Label("正在登入…", systemImage: "person.badge.key")
        case .gameRunning(let pid):
            Label(pid.map { "遊戲執行中（PID \(String($0))）" } ?? "正在啟動遊戲…", systemImage: "gamecontroller")
        case .conflict:
            Label("角色設定有衝突", systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
        case .failed(let message):
            HStack {
                Label(message, systemImage: "exclamationmark.triangle").foregroundStyle(.red)
                Spacer()
                Button("重試") { controller.retry() }
            }
        }
    }

    private func transferText(_ p: PatchProgress, done: Int64, total: Int64) -> String {
        var text = "\(sizeText(done)) / \(sizeText(total))"
        if let speed = p.bytesPerSecond, speed > 0 { text += "，每秒 \(sizeText(speed))" }
        if let eta = p.etaSeconds { text += "，約還要 \(durationText(eta))" }
        return text
    }

    /// GB above one GiB, else MB, in binary units like the Windows and Linux apps.
    private func sizeText(_ bytes: Int64) -> String {
        let value = Double(bytes)
        return value >= 1_073_741_824
            ? String(format: "%.1f GB", value / 1_073_741_824)
            : String(format: "%.1f MB", value / 1_048_576)
    }

    private func durationText(_ seconds: Int64) -> String {
        switch seconds {
        case ..<60: "不到 1 分鐘"
        case ..<3600: "\((seconds + 59) / 60) 分鐘"
        default: "\(seconds / 3600) 小時 \(seconds % 3600 / 60) 分"
        }
    }

    private var patchText: String {
        guard let p = controller.patchProgress, let index = p.index, let count = p.count else {
            return "正在更新遊戲…"
        }
        switch p.stage {
        case "applying": return "正在套用更新 \(index + 1)/\(count)：\(p.name ?? "")"
        default: return "正在下載更新 \(index + 1)/\(count)"
        }
    }

    private var stageText: String {
        switch controller.progress?.stage {
        case "extracting": "正在解壓縮 Wine…"
        case "booting_prefix": "正在建立 Wine 環境…"
        default: "正在下載 Wine（只需一次）…"
        }
    }
}
