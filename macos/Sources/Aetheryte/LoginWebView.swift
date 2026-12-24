import AetheryteKit
import Combine
import SwiftUI
import UniformTypeIdentifiers
import WebKit

/// The login page must be served from a host under ffxiv.com.tw for reCAPTCHA Enterprise.
enum LoginPage {
    static let scheme = "aetheryte-web"
    static let host = "aetheryte.ffxiv.com.tw"
    static let url = URL(string: "\(scheme)://\(host)/index.html")!
}

/// The three login fields; the native panel owns the button, status line and account menu.
struct LoginWebView: NSViewRepresentable {
    let controller: LaunchController
    let accounts: AccountsModel
    let webRoot: URL
    let theme: LauncherTheme?
    let language: String
    /// Locks the fields while logging in, playing or preparing.
    let locked: Bool
    /// The attempt id from the last Launch press; each new one sends one `request_submit`.
    let submitAttempt: Int?
    @Binding var height: CGFloat
    /// Enter in a field: the page asks the host to press Launch.
    let onSubmitIntent: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(controller: controller, accounts: accounts) }

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.setURLSchemeHandler(BundleSchemeHandler(root: webRoot), forURLScheme: LoginPage.scheme)
        config.userContentController.add(context.coordinator, name: "aetheryte")
        let view = ThemedWebView(frame: .zero, configuration: config)
        view.setValue(false, forKey: "drawsBackground")
        view.onAppearanceChange = { [weak coordinator = context.coordinator] in coordinator?.sendTheme() }
        view.navigationDelegate = context.coordinator
        context.coordinator.webView = view
        view.load(URLRequest(url: LoginPage.url))
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {
        let coordinator = context.coordinator
        let themeChanged = coordinator.parent?.theme != theme
        let languageChanged = coordinator.parent?.language != language
        coordinator.parent = self
        if themeChanged { coordinator.sendTheme() }
        if languageChanged { coordinator.sendLocale() }
        coordinator.setLocked(locked)
        if coordinator.submitAttempt != submitAttempt, let submitAttempt {
            coordinator.submitAttempt = submitAttempt
            coordinator.send(["type": "request_submit", "attempt": submitAttempt])
        }
    }

    static func dismantleNSView(_ view: WKWebView, coordinator: Coordinator) {
        view.configuration.userContentController.removeScriptMessageHandler(forName: "aetheryte")
    }

    /// Resends the theme when the system appearance or accent color changes.
    final class ThemedWebView: WKWebView {
        var onAppearanceChange: (() -> Void)?

        override func viewDidChangeEffectiveAppearance() {
            super.viewDidChangeEffectiveAppearance()
            onAppearanceChange?()
        }
    }

    @MainActor
    final class Coordinator: NSObject, WKScriptMessageHandler, WKNavigationDelegate {
        let controller: LaunchController
        var parent: LoginWebView?
        weak var webView: WKWebView?
        var submitAttempt: Int?
        private let bridge: LoginBridge
        private var finishedRuns: AnyCancellable?

        init(controller: LaunchController, accounts: AccountsModel) {
            self.controller = controller
            bridge = LoginBridge(controller: controller)
            super.init()
            bridge.accounts = accounts
            bridge.send = { [weak self] in self?.send($0) }
            bridge.onReady = { [weak self] in
                self?.sendTheme()
            }
            bridge.onSize = { [weak self] in self?.parent?.height = ceil($0) }
            bridge.onOpenURL = { NSWorkspace.shared.open($0) }
            bridge.onSubmitIntent = { [weak self] in self?.parent?.onSubmitIntent() }
            finishedRuns = controller.$finishedRuns.dropFirst().sink { [weak self] _ in
                self?.bridge.reset()
            }
        }

        func sendLocale() { bridge.sendLocale() }

        func setLocked(_ value: Bool) { bridge.setLocked(value) }

        func userContentController(_ ucc: WKUserContentController, didReceive message: WKScriptMessage) {
            guard let text = message.body as? String,
                  let object = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any]
            else { return }
            if object["type"] as? String == "ready" {
                NSLog("Aetheryte login page ready: origin=%@ recaptcha=%d",
                      object["origin"] as? String ?? "?", object["recaptchaLoaded"] as? Bool == true ? 1 : 0)
            }
            bridge.receive(object)
        }

        /// WebKit killed the page (memory pressure, crash): load it again; its ready resets the login.
        func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
            bridge.pageGone()
            webView.reload()
        }

        func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
            bridge.pageGone()
        }

        func sendTheme() {
            guard bridge.isPageReady, let webView else { return }
            let appearance = webView.effectiveAppearance
            send([
                "type": "theme", "platform": "macos", "scheme": appearance.isDark ? "dark" : "light",
                "vars": Theme.webVars(for: appearance, theme: parent?.theme),
            ])
        }

        func send(_ payload: [String: Any]) {
            guard let data = try? JSONSerialization.data(withJSONObject: payload),
                  let json = String(data: data, encoding: .utf8)
            else { return }
            webView?.evaluateJavaScript("window.__aetheryteReceive?.(\(json))")
        }
    }
}

/// Serves the bundled Svelte build; paths cannot escape `root`.
final class BundleSchemeHandler: NSObject, WKURLSchemeHandler {
    private let root: URL

    init(root: URL) { self.root = root.standardizedFileURL }

    func webView(_ webView: WKWebView, start task: WKURLSchemeTask) {
        guard let url = task.request.url else { return }
        let relative = url.path.isEmpty || url.path == "/" ? "index.html" : String(url.path.dropFirst())
        let file = root.appendingPathComponent(relative).standardizedFileURL
        guard file.path.hasPrefix(root.path + "/"), let data = try? Data(contentsOf: file) else {
            task.didFailWithError(URLError(.fileDoesNotExist))
            return
        }
        let mime = UTType(filenameExtension: file.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
        let response = HTTPURLResponse(
            url: url, statusCode: 200, httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": mime, "Content-Length": "\(data.count)"])!
        task.didReceive(response)
        task.didReceive(data)
        task.didFinish()
    }

    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {}
}
