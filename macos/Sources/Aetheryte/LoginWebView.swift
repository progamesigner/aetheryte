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

struct LoginWebView: NSViewRepresentable {
    let controller: LaunchController
    let webRoot: URL

    func makeCoordinator() -> Coordinator { Coordinator(controller: controller) }

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.setURLSchemeHandler(BundleSchemeHandler(root: webRoot), forURLScheme: LoginPage.scheme)
        config.userContentController.add(context.coordinator, name: "aetheryte")
        let view = WKWebView(frame: .zero, configuration: config)
        view.setValue(false, forKey: "drawsBackground")
        context.coordinator.webView = view
        view.load(URLRequest(url: LoginPage.url))
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {}

    static func dismantleNSView(_ view: WKWebView, coordinator: Coordinator) {
        view.configuration.userContentController.removeScriptMessageHandler(forName: "aetheryte")
    }

    @MainActor
    final class Coordinator: NSObject, WKScriptMessageHandler {
        let controller: LaunchController
        weak var webView: WKWebView?
        private var finishedRuns: AnyCancellable?

        init(controller: LaunchController) {
            self.controller = controller
            super.init()
            finishedRuns = controller.$finishedRuns.dropFirst().sink { [weak self] _ in
                self?.send(["type": "reset"])
            }
        }

        func userContentController(_ ucc: WKUserContentController, didReceive message: WKScriptMessage) {
            guard let text = message.body as? String,
                  let object = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any],
                  let type = object["type"] as? String
            else { return }
            switch type {
            case "ready":
                let loaded = object["recaptchaLoaded"] as? Bool ?? false
                NSLog("Aetheryte login page ready: origin=%@ recaptcha=%d",
                      object["origin"] as? String ?? "?", loaded ? 1 : 0)
            case "submit_login":
                let request = LoginRequest(
                    email: object["email"] as? String ?? "",
                    password: object["password"] as? String ?? "",
                    otp: object["otp"] as? String ?? "",
                    recaptchaToken: object["recaptchaToken"] as? String ?? "")
                Task {
                    let result = await controller.submitLogin(request)
                    var reply: [String: Any] = ["type": "login_result", "ok": result.ok]
                    if let message = result.message { reply["message"] = message }
                    send(reply)
                }
            default:
                break
            }
        }

        private func send(_ payload: [String: Any]) {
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
