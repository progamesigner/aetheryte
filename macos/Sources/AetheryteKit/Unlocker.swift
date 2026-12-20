import LocalAuthentication

/// How this Mac confirms it is its owner before saved secrets fill in.
public enum UnlockMethod: Equatable, Sendable {
    case touchID
    case password
}

/// What the system prompt ended in.
public enum UnlockResult: Equatable, Sendable {
    case verified
    /// Cancelled, or not verified this time.
    case refused
    /// This Mac cannot ask at all now, as with no login password set.
    case unavailable
}

/// Asks the person at the Mac to prove it is them; the system shows its own prompt.
public protocol Unlocker: Sendable {
    /// Nil when this Mac cannot ask at all, as with no login password set.
    func method() -> UnlockMethod?
    func unlock(reason: String) async -> UnlockResult
}

/// Touch ID, or the Mac's login password where there is no Touch ID or it is off.
public struct SystemUnlocker: Unlocker {
    public init() {}

    public func method() -> UnlockMethod? {
        guard LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) else { return nil }
        return LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil) ? .touchID : .password
    }

    public func unlock(reason: String) async -> UnlockResult {
        do {
            return try await LAContext().evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
                ? .verified : .refused
        } catch let error as LAError where error.code == .passcodeNotSet || error.code == .notInteractive {
            return .unavailable
        } catch {
            return .refused
        }
    }
}
