import AetheryteKit
import AppKit
import SwiftUI

@main
struct AetheryteApp: App {
    @StateObject private var controller: LaunchController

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
            profilesDir: home.appendingPathComponent(".aetheryte/profiles"))
        controller.start(arguments: Array(CommandLine.arguments.dropFirst()))
        _controller = StateObject(wrappedValue: controller)
    }

    var body: some Scene {
        Window("Aetheryte", id: "main") {
            ContentView(controller: controller)
                .frame(minWidth: 420, idealWidth: 460, minHeight: 560, idealHeight: 620)
                .onOpenURL { url in controller.start(arguments: [url.absoluteString]) }
        }
        .windowResizability(.contentSize)
    }
}

struct ContentView: View {
    @ObservedObject var controller: LaunchController

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section("遊戲") {
                    LabeledContent("遊戲目錄") {
                        HStack {
                            Text(controller.gameDir.isEmpty ? "尚未選擇" : controller.gameDir)
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .foregroundStyle(controller.gameDir.isEmpty ? .secondary : .primary)
                            Button("選擇…", action: pickGameDir)
                        }
                    }
                    Picker("執行環境", selection: $controller.arch) {
                        Text("x86_64（Rosetta）").tag(MacArch.x86_64Rosetta)
                        Text("ARM64EC + FEX（實驗性）").tag(MacArch.arm64Fex)
                    }
                    .disabled(!controller.canChangeRuntime)
                }
                Section {
                    StatusRow(controller: controller)
                }
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
            .fixedSize(horizontal: false, vertical: true)

            if let webRoot = Bundle.main.resourceURL?.appendingPathComponent("web") {
                LoginWebView(controller: controller, webRoot: webRoot)
                    .disabled(!controller.canLogin)
                    .opacity(controller.canLogin ? 1 : 0.5)
            }
        }
    }

    private func pickGameDir() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.message = "選擇包含 game 資料夾的 FINAL FANTASY XIV 目錄"
        if panel.runModal() == .OK, let url = panel.url {
            controller.gameDir = url.path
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
        case .ready:
            Label("準備就緒，請登入", systemImage: "checkmark.circle")
        case .loggingIn:
            Label("正在登入…", systemImage: "person.badge.key")
        case .gameRunning(let pid):
            Label(pid.map { "遊戲執行中（PID \(String($0))）" } ?? "正在啟動遊戲…", systemImage: "gamecontroller")
        case .failed(let message):
            HStack {
                Label(message, systemImage: "exclamationmark.triangle").foregroundStyle(.red)
                Spacer()
                Button("重試") { controller.prepareRuntime() }
            }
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
