import AetheryteKit
import AppKit
import SwiftUI
import UserNotifications

@main
struct AetheryteApp: App {
    @StateObject private var controller: LaunchController
    @StateObject private var feeds: FeedsModel
    @StateObject private var updates: UpdateModel
    @StateObject private var accounts: AccountsModel
    @StateObject private var themes: ThemeModel
    @StateObject private var session = SessionWindow()
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    init() {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let home = FileManager.default.homeDirectoryForCurrentUser
        let core: CoreBridge
        do {
            core = try CoreBridge()
        } catch {
            fatalError(error.localizedDescription)
        }
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        let updates = UpdateModel(
            core: core, replacer: BundleReplacer(bundleID: Bundle.main.bundleIdentifier ?? "com.progamesigner.Aetheryte"),
            app: Bundle.main.bundleURL,
            cache: caches.appendingPathComponent(Bundle.main.bundleIdentifier ?? "com.progamesigner.Aetheryte"),
            currentVersion: CoreBridge.version)
        AppDelegate.willTerminate = { updates.installOnQuit() }
        let dataDir = support.appendingPathComponent("Aetheryte")
        let defaults = UserDefaults.standard
        RegionSettings.moveLegacy(defaults)
        Words.shared.start(defaults: defaults)
        let region = RegionSettings(root: defaults, region: RegionSettings.taiwan)
        guard let layout = CoreBridge.regionLayout(home: home.appendingPathComponent(".aetheryte"), data: dataDir)
        else { fatalError("the core did not place the region folders") }
        let controller = LaunchController(
            core: core,
            defaults: region,
            appDefaults: defaults,
            dataDir: dataDir,
            layout: layout,
            machine: Host.current().localizedName ?? ProcessInfo.processInfo.hostName)
        let accounts = AccountsModel(
            list: AccountList(root: defaults, region: region, code: RegionSettings.taiwan),
            secrets: core, controller: controller, unlocker: SystemUnlocker(), settings: defaults)
        let session = SessionWindow()
        controller.onFinished = { NSApp.terminate(nil) }
        AppDelegate.gameSessionActive = { controller.gameSessionActive }
        AppDelegate.showLauncher = { session.show() }
        controller.onAttention = { message in
            session.show()
            Notifier.post(message.shown)
        }
        controller.start(arguments: Array(CommandLine.arguments.dropFirst()))
        _controller = StateObject(wrappedValue: controller)
        _themes = StateObject(wrappedValue: ThemeModel(all: CoreBridge.themes, defaults: defaults))
        _feeds = StateObject(wrappedValue: FeedsModel(core: core))
        _updates = StateObject(wrappedValue: updates)
        _accounts = StateObject(wrappedValue: accounts)
        _session = StateObject(wrappedValue: session)
    }

    /// The monochrome crystal (assets/icon/aetheryte-symbolic.svg) as a template image.
    static let menuBarIcon: NSImage? = {
        guard let url = Bundle.main.url(forResource: "MenuBarIcon", withExtension: "svg"),
              let svg = NSImage(contentsOf: url) else { return nil }
        return templateBitmap(of: svg, points: 18)
    }()

    /// Bitmaps at 1x and 2x: a status button may draw an SVG-backed image as nothing.
    static func templateBitmap(of source: NSImage, points: Int) -> NSImage? {
        let size = NSSize(width: points, height: points)
        let image = NSImage(size: size)
        for scale in [1, 2] {
            guard let rep = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: points * scale, pixelsHigh: points * scale,
                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0),
                let context = NSGraphicsContext(bitmapImageRep: rep) else { return nil }
            rep.size = size
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = context
            // The bitmap context draws in pixels; points scale up to fill the 2x bitmap.
            context.cgContext.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
            source.draw(in: NSRect(origin: .zero, size: size))
            NSGraphicsContext.restoreGraphicsState()
            image.addRepresentation(rep)
        }
        image.isTemplate = true
        return image
    }

    var body: some Scene {
        Window("Aetheryte", id: "main") {
            MainView(controller: controller, feeds: feeds, updates: updates) { session.hide() }
                .environmentObject(accounts)
                .environmentObject(themes)
                .frame(minWidth: 960, minHeight: 760)
                .modifier(Themed(themes: themes))
                // The whole app, so menus, alerts and Settings match; nil follows the system.
                .onChange(of: themes.current?.scheme, initial: true) { _, scheme in
                    NSApp.appearance = scheme.flatMap { NSAppearance(named: $0 == .dark ? .darkAqua : .aqua) }
                }
                .background(WindowReader { window in
                    session.window = window
                    if let window { session.place(window) }
                })
                .onOpenURL { url in controller.start(arguments: [url.absoluteString]) }
                .onChange(of: controller.gameProcessStarted) { _, started in
                    if started { session.hide() }
                }
        }
        .defaultSize(SessionWindow.openingSize)
        .windowResizability(.contentMinSize)

        Settings {
            SettingsView(controller: controller, updates: updates)
                .environmentObject(accounts)
                .environmentObject(themes)
                .modifier(Themed(themes: themes))
        }

        // Always inserted: SwiftUI saved an item it removed at launch as hidden by the user.
        MenuBarExtra {
            StatusMenu(controller: controller, session: session)
        } label: {
            if let crystal = Self.menuBarIcon {
                Image(nsImage: crystal).accessibilityLabel("Aetheryte")
            } else {
                Label("Aetheryte", systemImage: "gamecontroller")
            }
        }
    }
}

/// A view of its own, so that it follows a change of language.
private struct StatusMenu: View {
    @ObservedObject var controller: LaunchController
    @ObservedObject var session: SessionWindow

    var body: some View {
        let menu = StatusMenuModel(
            gameSession: controller.gameSessionActive, syncing: controller.phase == .syncing,
            windowShown: !session.hidden)
        if let status = menu.status {
            Text(status)
        }
        Button(menu.toggle) { session.hidden ? session.show() : session.hide() }
        Divider()
        Button(t("app.quit")) { NSApp.terminate(nil) }
            .keyboardShortcut("q")
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    /// Set by the app: a game runs or its settings still wait for their push.
    @MainActor static var gameSessionActive: () -> Bool = { false }
    @MainActor static var showLauncher: () -> Void = {}
    /// Hands a downloaded update to the installer helper.
    @MainActor static var willTerminate: () -> Void = {}

    @MainActor
    func applicationWillTerminate(_ notification: Notification) {
        Self.willTerminate()
    }

    /// Opening Aetheryte again (Finder, Dock, Spotlight) brings the launcher window back to the front.
    @MainActor
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        Self.showLauncher()
        return false
    }

    /// Closing the main window quits through CloseGuard; the window hidden for the game and the
    /// Settings window closing on their own never do.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    /// Quitting during a game session drops this run's settings push, so it asks first.
    @MainActor
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard Self.gameSessionActive() else { return .terminateNow }
        let alert = NSAlert()
        alert.messageText = t("app.quit_running")
        alert.addButton(withTitle: t("app.quit_short"))
        alert.addButton(withTitle: t("common.cancel"))
        NSApp.activate()
        return alert.runModal() == .alertFirstButtonReturn ? .terminateNow : .terminateCancel
    }
}

/// The launcher window: hidden, the launcher lives in the menu bar only, without a Dock icon.
@MainActor
final class SessionWindow: ObservableObject {
    @Published var hidden = false
    weak var window: NSWindow? {
        didSet { if let window, window !== oldValue { closeGuard.install(on: window) } }
    }
    /// Closing the main window quits, through the quit confirmation during a game session.
    private let closeGuard = CloseGuard()

    func hide() {
        NSApp.setActivationPolicy(.accessory)
        hidden = true
        window?.orderOut(nil)
    }

    static let openingSize = CGSize(width: 1200, height: 860)

    /// Every launch opens at the same size, centred on the display under the pointer.
    func place(_ window: NSWindow) {
        let pointer = NSEvent.mouseLocation
        guard let screen = NSScreen.screens.first(where: { NSMouseInRect(pointer, $0.frame, false) })
            ?? NSScreen.screens.first else { return }
        let area = screen.visibleFrame
        var frame = window.frame
        // SwiftUI has already put back the size of the last launch.
        frame.size.width = min(Self.openingSize.width, area.width)
        frame.size.height = min(Self.openingSize.height, area.height)
        frame.origin = NSPoint(x: area.midX - frame.width / 2, y: area.midY - frame.height / 2)
        window.setFrame(frame, display: true)
    }

    func show() {
        NSApp.setActivationPolicy(.regular)
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate()
        hidden = false
    }
}

/// Sits in front of SwiftUI's window delegate to turn a close into a quit; forwards everything else.
@MainActor
private final class CloseGuard: NSObject, NSWindowDelegate {
    private weak var original: NSWindowDelegate?

    func install(on window: NSWindow) {
        guard window.delegate !== self else { return }
        original = window.delegate
        window.delegate = self
    }

    /// Quitting closes the window; 取消 in the quit confirmation keeps it open.
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        NSApp.terminate(nil)
        return false
    }

    override func responds(to selector: Selector!) -> Bool {
        super.responds(to: selector) || (original?.responds(to: selector) ?? false)
    }

    override func forwardingTarget(for selector: Selector!) -> Any? {
        original?.responds(to: selector) == true ? original : super.forwardingTarget(for: selector)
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
