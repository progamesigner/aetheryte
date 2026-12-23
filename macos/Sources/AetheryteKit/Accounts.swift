import Combine
import Foundation

/// One region's settings, kept under `regions.<code>` of the launcher-wide defaults. Before 0.4.0
/// Taiwan's sat at the top; `moveLegacy` moves them once.
public final class RegionSettings: SettingsStore {
    public static let taiwan = "tw"
    private static let regionsKey = "regions"
    private static let legacyKeys = ["gameDir", "syncDir", "profile", "defaultUserDir"]
    private let root: SettingsStore
    private let region: String

    public init(root: SettingsStore, region: String) {
        self.root = root
        self.region = region
    }

    private var mine: [String: Any] {
        (root.object(forKey: Self.regionsKey) as? [String: Any])?[region] as? [String: Any] ?? [:]
    }

    public func object(forKey key: String) -> Any? { mine[key] }

    public func string(forKey key: String) -> String? { mine[key] as? String }

    public func set(_ value: Any?, forKey key: String) {
        var regions = root.object(forKey: Self.regionsKey) as? [String: Any] ?? [:]
        var mine = self.mine
        mine[key] = value
        regions[region] = mine
        root.set(regions, forKey: Self.regionsKey)
    }

    /// Moves pre-0.4.0 top-level settings under Taiwan unless Taiwan already has its own.
    public static func moveLegacy(_ root: SettingsStore) {
        var legacy: [String: Any] = [:]
        for key in legacyKeys {
            if let value = root.string(forKey: key) { legacy[key] = value }
        }
        guard !legacy.isEmpty else { return }
        var regions = root.object(forKey: regionsKey) as? [String: Any] ?? [:]
        if regions[taiwan] == nil {
            regions[taiwan] = legacy
            root.set(regions, forKey: regionsKey)
        }
        for key in legacyKeys { root.set(nil, forKey: key) }
    }
}

/// A saved game account; its password and one-time password key, if saved, are in the Keychain.
public struct Account: Equatable, Identifiable, Sendable {
    public let id: String
    public let region: String
    public var name: String
    public var email: String
    public var savedPassword: Bool
    public var savedTotp = false

    /// What the account menu shows: the name, else the email.
    public var label: String { name.trimmingCharacters(in: .whitespaces).isEmpty ? email : name }
}

/// The saved accounts (`accounts` in the defaults) and which one this region picked last
/// (`regions.<code>.account`). Secrets never pass through here.
@MainActor
public final class AccountList: ObservableObject {
    private static let accountsKey = "accounts"
    private static let selectedKey = "account"
    private let root: SettingsStore
    private let region: SettingsStore
    private let code: String
    /// This region's accounts, in the order they were added.
    @Published public private(set) var here: [Account] = []
    @Published public private(set) var selectedID: String?

    public init(root: SettingsStore, region: SettingsStore, code: String) {
        self.root = root
        self.region = region
        self.code = code
        reload()
    }

    public var selected: Account? { here.first { $0.id == selectedID } }

    public func find(_ id: String) -> Account? { here.first { $0.id == id } }

    private func all() -> [Account] {
        (root.object(forKey: Self.accountsKey) as? [[String: Any]] ?? []).compactMap { item in
            guard let id = item["id"] as? String, !id.isEmpty else { return nil }
            return Account(
                id: id, region: item["region"] as? String ?? "", name: item["name"] as? String ?? "",
                email: item["email"] as? String ?? "", savedPassword: item["savedPassword"] as? Bool ?? false,
                savedTotp: item["savedTotp"] as? Bool ?? false)
        }
    }

    private func save(_ accounts: [Account]) {
        root.set(
            accounts.map {
                [
                    "id": $0.id, "region": $0.region, "name": $0.name, "email": $0.email,
                    "savedPassword": $0.savedPassword, "savedTotp": $0.savedTotp,
                ]
            }, forKey: Self.accountsKey)
        reload()
    }

    private func reload() {
        here = all().filter { $0.region == code }
        let id = region.string(forKey: Self.selectedKey)
        selectedID = here.contains { $0.id == id } ? id : nil
    }

    public func select(_ id: String) {
        guard find(id) != nil else { return }
        region.set(id, forKey: Self.selectedKey)
        reload()
    }

    /// Adds and picks a new account.
    @discardableResult
    public func add(name: String, email: String) -> Account {
        let account = Account(
            id: UUID().uuidString.lowercased(), region: code, name: name.trimmingCharacters(in: .whitespaces),
            email: email.trimmingCharacters(in: .whitespaces), savedPassword: false)
        region.set(account.id, forKey: Self.selectedKey)
        save(all() + [account])
        return account
    }

    /// Picks the account with this email; when there is none, adds one holding only the email.
    public func remember(email: String) {
        let email = email.trimmingCharacters(in: .whitespaces)
        guard !email.isEmpty else { return }
        if let known = here.first(where: { $0.email.lowercased() == email.lowercased() }) {
            select(known.id)
        } else {
            add(name: "", email: email)
        }
    }

    public func edit(_ id: String, name: String, email: String) {
        update(id) {
            $0.name = name.trimmingCharacters(in: .whitespaces)
            $0.email = email.trimmingCharacters(in: .whitespaces)
        }
    }

    public func setSavedPassword(_ id: String, _ saved: Bool) { update(id) { $0.savedPassword = saved } }

    public func setSavedTotp(_ id: String, _ saved: Bool) { update(id) { $0.savedTotp = saved } }

    private func update(_ id: String, _ change: (inout Account) -> Void) {
        var accounts = all()
        guard let index = accounts.firstIndex(where: { $0.id == id && $0.region == code }) else { return }
        change(&accounts[index])
        save(accounts)
    }

    /// Removing the picked account picks none.
    public func remove(_ id: String) {
        if region.string(forKey: Self.selectedKey) == id { region.set(nil, forKey: Self.selectedKey) }
        save(all().filter { !($0.id == id && $0.region == code) })
    }
}

/// The system credential store, through the core; calls may block while macOS asks for access.
public protocol SecretAPI: Sendable {
    func password(account: String) -> Result<String?, SecretFailure>
    func setPassword(account: String, _ password: String) -> Result<Void, SecretFailure>
    func deletePassword(account: String) -> Result<Void, SecretFailure>
    /// The account's current code without handing its key out; nil when it keeps none.
    func totpCode(account: String) -> Result<OneTimeCode?, SecretFailure>
    /// The code for a key not saved yet; nil when it is no usable key.
    func previewTotp(_ key: String) -> OneTimeCode?
    func setTotp(account: String, _ key: String) -> Result<Void, SecretFailure>
    func deleteTotp(account: String) -> Result<Void, SecretFailure>
}

/// A one-time password and when it expires, in Unix milliseconds as the login page counts.
public struct OneTimeCode: Equatable, Sendable, Decodable {
    public let code: String
    public let expiresAt: Int64

    public init(code: String, expiresAt: Int64) {
        self.code = code
        self.expiresAt = expiresAt
    }

    /// Spaced as authenticators show it, to compare at a glance.
    public var spaced: String { code.count == 6 ? "\(code.prefix(3)) \(code.suffix(3))" : code }
}

public struct SecretFailure: Error, Equatable, Sendable {
    /// The core's kind: "unavailable", "failed" or "invalid".
    public let kind: String

    public var message: String {
        kind == "unavailable" ? "找不到鑰匙圈，無法讀取或儲存密碼。" : "無法存取鑰匙圈裡的密碼。"
    }
}

/// Saved accounts as the window uses them: picking one, filling the login page with its email
/// and saved password, and adding, editing or removing accounts with their Keychain entries.
@MainActor
public final class AccountsModel: ObservableObject {
    public let list: AccountList
    private let secrets: SecretAPI
    private let controller: LaunchController
    private let unlocker: (any Unlocker)?
    private let settings: SettingsStore?
    private static let unlockKey = "unlockBeforeLogin"
    /// Launcher-wide: saved secrets fill in only after Touch ID or the Mac password, at Launch.
    @Published public var unlockFirst: Bool {
        didSet {
            settings?.set(unlockFirst, forKey: Self.unlockKey)
            refill()
        }
    }
    /// The system prompt is up; another Launch press must not open a second one.
    private var unlocking = false
    /// The locked account whose fields were opened because this Mac cannot ask: its saved secrets
    /// stay unread and what is typed is sent. Picking an account or the setting resets it.
    private var typing: String?
    /// Says why the fields opened without filling in; the login panel shows it once.
    @Published public var unlockNotice: String?
    /// Posts a host→page message; the login bridge sets it.
    public var send: ([String: Any]) -> Void = { _ in }
    /// The last Keychain or settings failure, for the 帳號 settings to show.
    @Published public var failure: String?
    /// The account menu asked Settings to open on 帳號, adding an account when `adding`.
    @Published public var request: Request?

    public enum Request: Equatable, Sendable { case manage, add }

    /// Bumped by every code read, so only the latest refresh fills the page.
    private var totpGeneration = 0
    /// Bumped by every password fill, so a read that a later lock or pick overtook is dropped.
    private var passwordGeneration = 0
    private var phaseWatch: AnyCancellable?

    public init(
        list: AccountList, secrets: SecretAPI, controller: LaunchController, unlocker: (any Unlocker)? = nil,
        settings: SettingsStore? = nil
    ) {
        self.list = list
        self.secrets = secrets
        self.controller = controller
        self.unlocker = unlocker
        self.settings = settings
        unlockFirst = settings?.object(forKey: Self.unlockKey) as? Bool ?? false
        controller.onLoggedIn = { [weak list] in list?.remember(email: $0) }
        // After a failed login the code sent is used up; the next try needs the next one.
        var wanted = true
        phaseWatch = controller.$phase.sink { [weak self] phase in
            let now = Self.wantsCode(phase)
            if now, !wanted { self?.fillTotp() }
            wanted = now
        }
    }

    /// Only before a login is sent may the page want a fresh code.
    public nonisolated static func wantsCode(_ phase: LaunchController.Phase) -> Bool {
        switch phase {
        case .loggingIn, .gameRunning, .conflict: false
        default: true
        }
    }

    /// Refused while a login may be under way; switching then would change it.
    public func pick(_ id: String) {
        guard controller.canChangeSettings, list.selectedID != id, list.find(id) != nil else { return }
        list.select(id)
        refill()
    }

    /// Sends the picked account's email and clears the rest, then its saved secrets once read.
    public func refill() {
        typing = nil
        guard let account = list.selected, controller.phase == .ready else { return }
        send(["type": "prefill", "email": account.email, "password": "", "otp": "", "otpExpiresAt": NSNull()])
        fillPassword()
    }

    /// How this Mac would unlock, for the 帳號 settings; nil when it cannot.
    public var unlockMethod: UnlockMethod? { unlocker?.method() }

    /// Unlocking is on and the account saved all it needs to log in once unlocked.
    public func locks(_ account: Account) -> Bool {
        unlockFirst && unlocker != nil && account.savedPassword && account.savedTotp
    }

    /// The picked account's fields stay locked until the system unlocks them.
    private func waitsForUnlock(_ account: Account) -> Bool { locks(account) && typing != account.id }

    /// How Launch unlocks the picked account, for its icon; nil when it fills in without asking.
    @Published public private(set) var launchUnlock: UnlockMethod?

    /// The Keychain is read off the main actor; the page only gets it while still waiting for a login.
    /// A locked account's secrets wait for Launch, and the page says so.
    @discardableResult
    public func fillPassword() -> Task<Void, Never>? {
        passwordGeneration += 1
        let generation = passwordGeneration
        let locked = list.selected.map(locks) ?? false
        let waits = list.selected.map(waitsForUnlock) ?? false
        launchUnlock = waits ? unlockMethod ?? .password : nil
        send(["type": "prefill", "pending": waits])
        fillTotp()
        if locked { return nil }
        guard let account = list.selected, account.savedPassword else { return nil }
        let secrets = secrets
        return Task {
            let result = await Task.detached { secrets.password(account: account.id) }.value
            switch result {
            case .success(let password?):
                guard generation == passwordGeneration, list.selectedID == account.id, controller.phase == .ready
                else { return }
                send(["type": "prefill", "email": account.email, "password": password])
            case .success(nil):
                break
            case .failure(let failure):
                self.failure = failure.message
            }
        }
    }

    /// Fills the picked account's current code, then reads the next one when it expires.
    @discardableResult
    public func fillTotp() -> Task<Void, Never>? {
        totpGeneration += 1
        let generation = totpGeneration
        guard let account = list.selected, account.savedTotp, !locks(account) else { return nil }
        let secrets = secrets
        return Task {
            let result = await Task.detached { secrets.totpCode(account: account.id) }.value
            switch result {
            case .success(let code?):
                guard generation == totpGeneration, list.selectedID == account.id,
                    Self.wantsCode(controller.phase)
                else { return }
                send(["type": "prefill", "otp": code.code, "otpExpiresAt": code.expiresAt])
                let now = Int64(Date().timeIntervalSince1970 * 1000)
                // A little past the end of the step, so the clock has surely moved on.
                let wait = max(250, code.expiresAt - now + 250)
                do { try await Task.sleep(for: .milliseconds(wait)) } catch { return }
                if generation == totpGeneration { fillTotp() }
            case .success(nil):
                break
            case .failure(let failure):
                self.failure = failure.message
            }
        }
    }

    /// Launch for a locked account: asks the system first, then fills the saved password and code.
    /// True when Launch may go on; false leaves the page as it is.
    public func unlockForLaunch() async -> Bool {
        guard let account = list.selected, waitsForUnlock(account), let unlocker else { return true }
        guard !unlocking else { return false }
        unlocking = true
        defer { unlocking = false }
        switch await unlocker.unlock(reason: "填入「\(account.label)」儲存的密碼並登入") {
        case .verified: break
        case .refused: return false
        case .unavailable:
            // Without a way to ask the account must stay usable: open the fields, fill nothing.
            typing = account.id
            fillPassword()
            unlockNotice = "這台 Mac 現在無法確認是你本人，所以沒有填入儲存的密碼和一次性密碼。欄位已經解鎖，請自己輸入後再按啟動遊戲。"
            return false
        }
        var fill: [String: Any] = ["type": "prefill"]
        let secrets = secrets
        if account.savedPassword {
            switch await Task.detached(operation: { secrets.password(account: account.id) }).value {
            case .success(let password): fill["password"] = password ?? ""
            case .failure(let failure):
                self.failure = failure.message
                return false
            }
        }
        if account.savedTotp {
            switch await Task.detached(operation: { secrets.totpCode(account: account.id) }).value {
            case .success(let code?):
                fill["otp"] = code.code
                fill["otpExpiresAt"] = code.expiresAt
            case .success(nil): break
            case .failure(let failure):
                self.failure = failure.message
                return false
            }
        }
        // The prompt can stay up a while; by then another account or no login may be wanted.
        guard list.selectedID == account.id, controller.phase == .ready else { return false }
        send(fill)
        return true
    }

    /// The code for a key typed into the account sheet, to compare with the phone's.
    public func previewTotp(_ key: String) -> OneTimeCode? { secrets.previewTotp(key) }

    /// 新增帳號. An empty password or a nil key saves none.
    public func add(name: String, email: String, password: String, totpKey: String?) async {
        let id = list.add(name: name, email: email).id
        if !password.isEmpty { await store(password: password, for: id) }
        if let totpKey { await store(totpKey: totpKey, for: id) }
        refill(ifPicked: id)
    }

    public func rename(_ id: String, name: String, email: String) {
        list.edit(id, name: name, email: email)
        refill(ifPicked: id)
    }

    /// Updates the saved password: an empty one keeps it, nil forgets it.
    public func setPassword(_ id: String, _ password: String?) async {
        if password?.isEmpty == true { return }
        await store(password: password, for: id)
        refill(ifPicked: id)
    }

    /// Updates the saved one-time password key; nil forgets it.
    public func setTotpKey(_ id: String, _ key: String?) async {
        await store(totpKey: key, for: id)
        refill(ifPicked: id)
    }

    private func refill(ifPicked id: String) {
        if list.selectedID == id { refill() }
    }

    private func store(password: String?, for id: String) async {
        let secrets = secrets
        let result = await Task.detached {
            if let password { secrets.setPassword(account: id, password) } else { secrets.deletePassword(account: id) }
        }.value
        record(result) { $0.setSavedPassword(id, password != nil) }
    }

    private func store(totpKey: String?, for id: String) async {
        let secrets = secrets
        let result = await Task.detached {
            if let totpKey { secrets.setTotp(account: id, totpKey) } else { secrets.deleteTotp(account: id) }
        }.value
        record(result) { $0.setSavedTotp(id, totpKey != nil) }
    }

    public func remove(_ id: String) async {
        guard let account = list.find(id) else { return }
        list.remove(id)
        let secrets = secrets
        if account.savedPassword {
            let result = await Task.detached { secrets.deletePassword(account: id) }.value
            if case .failure(let failure) = result { self.failure = failure.message }
        }
        if account.savedTotp {
            let result = await Task.detached { secrets.deleteTotp(account: id) }.value
            if case .failure(let failure) = result { self.failure = failure.message }
        }
    }

    private func record(_ result: Result<Void, SecretFailure>, then mark: (AccountList) -> Void) {
        switch result {
        case .success: mark(list)
        case .failure(let failure): self.failure = failure.message
        }
    }
}
