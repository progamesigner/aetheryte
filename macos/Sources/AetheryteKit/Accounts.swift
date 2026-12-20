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

/// A saved game account; its password, if saved, is in the Keychain.
public struct Account: Equatable, Identifiable, Sendable {
    public let id: String
    public let region: String
    public var name: String
    public var email: String
    public var savedPassword: Bool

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
                email: item["email"] as? String ?? "", savedPassword: item["savedPassword"] as? Bool ?? false)
        }
    }

    private func save(_ accounts: [Account]) {
        root.set(
            accounts.map {
                ["id": $0.id, "region": $0.region, "name": $0.name, "email": $0.email, "savedPassword": $0.savedPassword]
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

    public func edit(_ id: String, name: String, email: String) {
        update(id) {
            $0.name = name.trimmingCharacters(in: .whitespaces)
            $0.email = email.trimmingCharacters(in: .whitespaces)
        }
    }

    public func setSavedPassword(_ id: String, _ saved: Bool) { update(id) { $0.savedPassword = saved } }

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
}

public struct SecretFailure: Error, Equatable, Sendable {
    /// The core's kind: "unavailable" or "failed".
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
    /// Posts a host→page message; the login bridge sets it.
    public var send: ([String: Any]) -> Void = { _ in }
    /// The last Keychain or settings failure, for the 帳號 settings to show.
    @Published public var failure: String?
    /// The account menu asked Settings to open on 帳號, adding an account when `adding`.
    @Published public var request: Request?

    public enum Request: Equatable, Sendable { case manage, add }

    public init(list: AccountList, secrets: SecretAPI, controller: LaunchController) {
        self.list = list
        self.secrets = secrets
        self.controller = controller
    }

    /// Refused while a login may be under way; switching then would change it.
    public func pick(_ id: String) {
        guard controller.canChangeSettings, list.selectedID != id, list.find(id) != nil else { return }
        list.select(id)
        refill()
    }

    /// Sends the picked account's email, then its saved password once read.
    public func refill() {
        guard let account = list.selected, controller.phase == .ready else { return }
        send(["type": "prefill", "email": account.email, "password": ""])
        fillPassword()
    }

    /// The Keychain is read off the main actor; the page only gets it while still waiting for a login.
    @discardableResult
    public func fillPassword() -> Task<Void, Never>? {
        guard let account = list.selected, account.savedPassword else { return nil }
        let secrets = secrets
        return Task {
            let result = await Task.detached { secrets.password(account: account.id) }.value
            switch result {
            case .success(let password?):
                guard list.selectedID == account.id, controller.phase == .ready else { return }
                send(["type": "prefill", "email": account.email, "password": password])
            case .success(nil):
                break
            case .failure(let failure):
                self.failure = failure.message
            }
        }
    }

    /// 新增帳號 (nil id) or 編輯帳號. A nil password keeps the saved one; `remember` off forgets it.
    public func save(id: String?, name: String, email: String, remember: Bool, password: String?) async {
        let account: Account
        if let id, let existing = list.find(id) {
            list.edit(id, name: name, email: email)
            account = existing
        } else {
            account = list.add(name: name, email: email)
        }
        let secrets = secrets
        let id = account.id
        if remember, let password, !password.isEmpty {
            let result = await Task.detached { secrets.setPassword(account: id, password) }.value
            record(result, saved: true, id: id)
        } else if !remember, account.savedPassword {
            let result = await Task.detached { secrets.deletePassword(account: id) }.value
            record(result, saved: false, id: id)
        }
        if list.selectedID == id { refill() }
    }

    public func remove(_ id: String) async {
        guard let account = list.find(id) else { return }
        list.remove(id)
        guard account.savedPassword else { return }
        let secrets = secrets
        let result = await Task.detached { secrets.deletePassword(account: id) }.value
        if case .failure(let failure) = result { self.failure = failure.message }
    }

    private func record(_ result: Result<Void, SecretFailure>, saved: Bool, id: String) {
        switch result {
        case .success: list.setSavedPassword(id, saved)
        case .failure(let failure): self.failure = failure.message
        }
    }
}
