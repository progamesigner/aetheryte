import Foundation

/// Routes the login page's messages (CONTRACTS.md, web bridge) to the controller and back, without
/// WebKit, so the ordering rules can be tested. The app wires the WebKit and AppKit side effects.
@MainActor
public final class LoginBridge {
    public let controller: LaunchController
    /// Posts a host→page message.
    public var send: ([String: Any]) -> Void = { _ in }
    /// A fresh page said ready: send the theme (the bridge sends the rest).
    public var onReady: () -> Void = {}
    public var onSize: (Double) -> Void = { _ in }
    public var onOpenURL: (URL) -> Void = { _ in }
    public var onSubmitIntent: () -> Void = {}
    /// Saved accounts: their email and password fill the page, and they post through this bridge.
    public var accounts: AccountsModel? {
        didSet { accounts?.send = { [weak self] in self?.send($0) } }
    }
    private var pageReady = false
    public var isPageReady: Bool { pageReady }
    /// What the host wants the page's fields locked to, and what the page was last told.
    private var wantLocked: Bool?
    public private(set) var pageLocked: Bool?

    public init(controller: LaunchController) {
        self.controller = controller
        // Ends the page's submitting state; a late answer for the dropped attempt is ignored here.
        controller.onLoginTimeout = { [weak self] in
            self?.send(["type": "login_result", "ok": false, "message": $0.shown])
        }
    }

    /// Handles one page→host message. Returns the login task for `submit_login`, so tests can await it.
    @discardableResult
    public func receive(_ object: [String: Any]) -> Task<Void, Never>? {
        guard let type = object["type"] as? String else { return nil }
        // The page measures itself before reCAPTCHA lets it say ready, and may never resend it.
        if type == "size" {
            if let value = object["height"] as? Double, value > 0 { onSize(value) }
            return nil
        }
        // Until the new page says ready, anything else comes from the page that went away.
        guard pageReady || type == "ready" else { return nil }
        switch type {
        case "ready":
            pageReady = true
            pageLocked = nil
            onReady()
            sendLocale()
            syncLock()
            // A fresh page starts empty: give it the picked account, else the one it last showed.
            let email = accounts?.list.selected?.email ?? controller.accountEmail
            if !email.isEmpty {
                send(["type": "prefill", "email": email])
            }
            controller.pageReady(recaptchaLoaded: object["recaptchaLoaded"] as? Bool ?? false)
            accounts?.fillPassword()
        case "validity":
            controller.formChanged(email: object["email"] as? String ?? "")
        case "open_url":
            // Only https links (Google's reCAPTCHA notice) leave the page.
            if let text = object["url"] as? String, let url = URL(string: text), url.scheme == "https" {
                onOpenURL(url)
            }
        case "submit_intent":
            onSubmitIntent()
        case "verifying":
            if let attempt = object["attempt"] as? Int { controller.loginVerifying(attempt: attempt) }
        case "submit_error":
            // The page already shows its own error; it is never echoed back.
            guard let attempt = object["attempt"] as? Int else { break }
            var message = (object["message"] as? String).map(Message.text)
            if message == nil, object["reason"] as? String == "recaptcha" { message = .key("login.verify_failed") }
            controller.loginEnded(attempt: attempt, message: message)
        case "submit_login":
            // An answer to an older attempt gets no reply: login_result would end the current one.
            guard let attempt = object["attempt"] as? Int, attempt == controller.currentAttempt else { break }
            let request = LoginRequest(
                email: object["email"] as? String ?? "",
                password: object["password"] as? String ?? "",
                otp: object["otp"] as? String ?? "",
                recaptchaToken: object["recaptchaToken"] as? String ?? "")
            let generation = controller.pageGeneration
            return Task {
                let result = await controller.submitLogin(request, attempt: attempt)
                // A reloaded page never asked; it starts clean.
                guard generation == controller.pageGeneration else { return }
                var reply: [String: Any] = ["type": "login_result", "ok": result.ok]
                if let message = result.message { reply["message"] = message.shown }
                send(reply)
            }
        default:
            break
        }
        return nil
    }

    /// The web process died or a new navigation started: drop its messages and cancel its login.
    public func pageGone() {
        pageReady = false
        pageLocked = nil
        controller.pageGone()
    }

    /// Locks or unlocks the page's fields; sends only when the page would change.
    public func setLocked(_ value: Bool) {
        wantLocked = value
        syncLock()
    }

    /// The page's language, with the host's error it may show in the new words.
    public func sendLocale() {
        guard pageReady else { return }
        var message: [String: Any] = ["type": "locale", "value": Words.shared.language]
        if case .failed(let error)? = controller.loginStage { message["error"] = error.shown }
        send(message)
    }

    /// Clears the page, which also unlocks it: the host's record follows, then re-locks if wanted.
    public func reset() {
        send(["type": "reset"])
        pageLocked = false
        syncLock()
        // The reset clears the password; a saved one goes back in for the next launch.
        accounts?.fillPassword()
    }

    private func syncLock() {
        guard pageReady else { return }
        let value = wantLocked ?? true
        guard pageLocked != value else { return }
        pageLocked = value
        send(["type": "lock", "value": value])
    }
}
