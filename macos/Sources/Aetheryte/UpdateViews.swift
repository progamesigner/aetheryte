import AetheryteKit
import SwiftUI

/// What stops a restart right now; nil when nothing does.
enum UpdateBlocker: Equatable {
    case game, work

    init?(_ phase: LaunchController.Phase) {
        switch phase {
        case .ready, .failed, .awaitingInstall: return nil
        case .gameRunning: self = .game
        default: self = .work
        }
    }
}

/// The title bar pill: the newest version, download progress, or a restart prompt.
struct UpdatePill: View {
    @ObservedObject var updates: UpdateModel
    let blocker: UpdateBlocker?
    @Environment(\.look) private var look

    var body: some View {
        if updates.stage != .none {
            Button { updates.presented.toggle() } label: { label }
                .buttonStyle(.plain)
                .help(accessibility)
                .accessibilityLabel(accessibility)
                .popover(isPresented: $updates.presented, arrowEdge: .bottom) {
                    UpdatePopover(updates: updates, blocker: blocker) { updates.presented = false }
                }
        }
    }

    private var collapsed: Bool { updates.collapsed && !updates.presented && !isDownloading }

    private var isDownloading: Bool {
        if case .downloading = updates.stage { true } else { false }
    }

    private var isReady: Bool {
        if case .ready = updates.stage { true } else { false }
    }

    private var label: some View {
        HStack(spacing: 5) {
            UpdateGlyph(stage: updates.stage)
            if !collapsed { Text(text) }
        }
        .font(.system(size: 12, weight: .semibold))
        .monospacedDigit()
        .padding(.horizontal, collapsed ? 6 : 9)
        .frame(height: 22)
        .foregroundStyle(isReady && !collapsed ? look.onAccent : look.link)
        .background(Capsule().fill(background))
        .overlay(alignment: .topTrailing) {
            if collapsed {
                Circle().fill(look.link).frame(width: 6, height: 6).offset(x: -1, y: 1)
            }
        }
        .contentShape(Capsule())
    }

    private var background: Color {
        if collapsed { return .clear }
        return isReady ? look.accent : look.accent.opacity(0.18)
    }

    private var text: String {
        switch updates.stage {
        case .none: ""
        case .available(let info): "\(info.version) 可更新"
        case .downloading(_, let progress): "下載中 \(Int(progress.fraction * 100))%"
        case .ready: "重新啟動以更新"
        }
    }

    private var accessibility: String {
        switch updates.stage {
        case .available(let info): "有新版本 \(info.version)"
        default: text
        }
    }
}

/// An arrow in a ring that fills while downloading; a check once ready.
private struct UpdateGlyph: View {
    let stage: UpdateModel.Stage

    var body: some View {
        ZStack {
            switch stage {
            case .ready:
                Image(systemName: "checkmark.circle")
            case .downloading(_, let progress):
                Circle().stroke(lineWidth: 1.4).opacity(0.3)
                Circle().trim(from: 0, to: progress.fraction)
                    .stroke(style: StrokeStyle(lineWidth: 1.4, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                Image(systemName: "arrow.up").font(.system(size: 7, weight: .bold))
            default:
                Image(systemName: "arrow.up.circle")
            }
        }
        .frame(width: 14, height: 14)
    }
}

/// The highlights, scrolling past 200 points so the buttons below always stay in view.
private struct UpdateNotes: View {
    let lines: [String]
    @State private var more = false
    @Environment(\.look) private var look

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Circle().fill(look.link).frame(width: 5, height: 5)
                        Text(line)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.trailing, 8)
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(maxHeight: 200)
        .fixedSize(horizontal: false, vertical: true)
        .onScrollGeometryChange(for: Bool.self) { geometry in
            geometry.contentOffset.y + geometry.containerSize.height < geometry.contentSize.height - 1
        } action: { _, below in
            more = below
        }
        // Fades the last lines while more wait below.
        .mask {
            VStack(spacing: 0) {
                Color.black
                LinearGradient(colors: [.black, more ? .clear : .black], startPoint: .top, endPoint: .bottom)
                    .frame(height: 32)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("更新內容")
    }
}

private struct UpdatePopover: View {
    @ObservedObject var updates: UpdateModel
    let blocker: UpdateBlocker?
    let close: () -> Void
    @Environment(\.openURL) private var openURL
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                RoundedRectangle(cornerRadius: 10)
                    .fill(look.accent)
                    .frame(width: 40, height: 40)
                    .overlay {
                        Image(systemName: isReady ? "checkmark" : "arrow.up")
                            .font(.system(size: 18, weight: .semibold))
                            .foregroundStyle(look.onAccent)
                    }
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.headline)
                    Text(subtitle).font(.caption).secondaryText().monospacedDigit()
                }
            }
            if case .available(let info) = updates.stage, !info.highlights.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("更新內容").font(.caption.weight(.semibold)).secondaryText()
                    UpdateNotes(lines: info.highlights)
                    notesLink(info)
                }
            } else if case .available(let info) = updates.stage {
                notesLink(info)
            }
            if case .downloading(_, let progress) = updates.stage {
                VStack(alignment: .leading, spacing: 6) {
                    ProgressView(value: progress.fraction)
                    Text("已下載 \(Self.size(progress.downloaded)) / \(Self.size(progress.total))，可以照常登入、玩遊戲。")
                        .font(.caption).secondaryText().monospacedDigit()
                }
            }
            if let note {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "info.circle")
                    Text(note).fixedSize(horizontal: false, vertical: true)
                }
                .font(.caption)
                .secondaryText()
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 8).fill(.quaternary.opacity(0.5)))
            }
            HStack(spacing: 8) {
                Spacer()
                buttons
            }
        }
        .padding(16)
        .frame(width: 320)
    }

    private var isReady: Bool {
        if case .ready = updates.stage { true } else { false }
    }

    private var title: String {
        switch updates.stage {
        case .none: ""
        case .available(let info), .downloading(let info, _): "Aetheryte \(info.version) 已推出"
        case .ready(let info, _): "Aetheryte \(info.version) 已下載"
        }
    }

    private var subtitle: String {
        switch updates.stage {
        case .ready: return "重新啟動後套用"
        case .available(let info), .downloading(let info, _):
            guard let file = info.file, updates.mode == .install else { return "目前 \(updates.currentVersion)" }
            return "目前 \(updates.currentVersion) · 約 \(Self.size(file.size))"
        case .none: return ""
        }
    }

    private var note: String? {
        switch updates.stage {
        case .available:
            if let failure = updates.failure { return failure }
            switch updates.mode {
            case .install: return nil
            case .moveToApplications: return "先把 Aetheryte 拖到「應用程式」資料夾，才能自動更新。"
            case .manual: return "這個資料夾沒有寫入權限，請到下載頁面取得新版。"
            }
        case .ready:
            switch blocker {
            case .game: return "遊戲執行中不會打擾你，結束遊戲、關閉 Aetheryte 後會自動安裝。"
            case .work: return "目前的工作完成後才能重新啟動。"
            case nil: return "不急著重新啟動也沒關係，下次關閉 Aetheryte 時會自動安裝。"
            }
        default: return nil
        }
    }

    @ViewBuilder
    private var buttons: some View {
        switch updates.stage {
        case .available(let info):
            Button("稍後") { updates.later(); close() }
            if updates.mode == .install {
                Button("下載並更新") { Task { await updates.download() } }
                    .keyboardShortcut(.defaultAction)
            } else {
                Button("前往下載") { open(info.notesUrl); close() }
                    .keyboardShortcut(.defaultAction)
            }
        case .downloading:
            Button("在背景下載") { close() }.keyboardShortcut(.defaultAction)
        case .ready:
            Button("稍後") { updates.later(); close() }
            Button("立即重新啟動") {
                updates.restart()
                NSApp.terminate(nil)
            }
            .keyboardShortcut(.defaultAction)
            .disabled(blocker != nil)
        case .none:
            EmptyView()
        }
    }

    private func notesLink(_ info: UpdateInfo) -> some View {
        Button("完整更新說明 ↗") { open(info.notesUrl) }
            .buttonStyle(.link)
            .font(.caption)
    }

    private func open(_ link: String) {
        if let url = URL(string: link) { openURL(url) }
    }

    static func size(_ bytes: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
    }
}
