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
    /// Both secrets are encrypted with the system key; the Keychain holds nothing readable.
    public var sealed = false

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
                savedTotp: item["savedTotp"] as? Bool ?? false, sealed: item["sealed"] as? Bool ?? false)
        }
    }

    private func save(_ accounts: [Account]) {
        root.set(
            accounts.map {
                [
                    "id": $0.id, "region": $0.region, "name": $0.name, "email": $0.email,
                    "savedPassword": $0.savedPassword, "savedTotp": $0.savedTotp, "sealed": $0.sealed,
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

    public func setSealed(_ id: String, _ sealed: Bool) { update(id) { $0.sealed = sealed } }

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

/// What the credential store keeps for an account; the raw values are the core's names.
public enum Secret: String, Sendable {
    case password, totp
    case sealedPassword = "sealed_password"
    case sealedTotp = "sealed_totp"

    var sealed: Secret {
        switch self {
        case .password, .sealedPassword: .sealedPassword
        case .totp, .sealedTotp: .sealedTotp
        }
    }
}

/// The system credential store, through the core; calls may block while macOS asks for access.
public protocol SecretAPI: Sendable {
    func read(_ secret: Secret, of account: String) -> Result<String?, SecretFailure>
    func write(_ value: String, as secret: Secret, of account: String) -> Result<Void, SecretFailure>
    func delete(_ secret: Secret, of account: String) -> Result<Void, SecretFailure>
    /// The account's current code without handing its key out; nil when it keeps none.
    func totpCode(account: String) -> Result<OneTimeCode?, SecretFailure>
    /// The code for a key not saved yet; nil when it is no usable key.
    func previewTotp(_ key: String) -> OneTimeCode?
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

    public var message: Message {
        switch kind {
        case "unavailable": .key("secrets.missing")
        case "seal": .key("unlock.encrypt_failed")
        default: .key("secrets.denied")
        }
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
    private let vault: any SecretVault
    private let settings: SettingsStore?
    private static let unlockKey = "unlockBeforeLogin"
    private static let vaultKey = "unlockKey"
    /// Launcher-wide: saved secrets are encrypted, and fill in only after Touch ID or the Mac password.
    @Published public private(set) var unlockFirst: Bool
    /// Encrypted secrets could not be read back; the settings offer to turn unlocking off without them.
    @Published public var offersForget = false
    /// The system prompt is up; another Launch press must not open a second one.
    private var unlocking = false
    /// The locked account whose fields were opened because this Mac cannot ask: its saved secrets
    /// stay unread and what is typed is sent. Picking an account or the setting resets it.
    private var typing: String?
    /// Says why the fields opened without filling in; the login panel shows it once.
    @Published public var unlockNotice: Message?
    /// Posts a host→page message; the login bridge sets it.
    public var send: ([String: Any]) -> Void = { _ in }
    /// The last Keychain or settings failure, for the 帳號 settings to show.
    @Published public var failure: Message?
    /// The account menu asked Settings to open on 帳號, adding an account when `adding`.
    @Published public var request: Request?

    public enum Request: Equatable, Sendable { case manage, add }

    /// Bumped by every code read, so only the latest refresh fills the page.
    private var totpGeneration = 0
    /// Bumped by every password fill, so a read that a later lock or pick overtook is dropped.
    private var passwordGeneration = 0
    private var refillPending = false
    private var phaseWatch: AnyCancellable?

    public init(
        list: AccountList, secrets: SecretAPI, controller: LaunchController, unlocker: (any Unlocker)? = nil,
        vault: any SecretVault = SystemVault(), settings: SettingsStore? = nil
    ) {
        self.list = list
        self.secrets = secrets
        self.controller = controller
        self.unlocker = unlocker
        self.vault = vault
        self.settings = settings
        unlockFirst = settings?.object(forKey: Self.unlockKey) as? Bool ?? false
        controller.onLoggedIn = { [weak list] in list?.remember(email: $0) }
        // After a failed login the code sent is used up; the next try needs the next one.
        var wanted = true
        phaseWatch = controller.$phase.sink { [weak self] phase in
            let now = Self.wantsCode(phase)
            // Published sends the new phase before controller.phase changes.
            if phase == .ready, self?.refillPending == true {
                self?.fillSelection(in: phase)
            } else if now, !wanted {
                self?.fillTotp()
            }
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
        guard list.selectedID != nil else { return }
        refillPending = controller.phase != .ready
        if !refillPending { fillSelection(in: controller.phase) }
    }

    private func fillSelection(in phase: LaunchController.Phase) {
        refillPending = false
        var fields: [String: Any] = ["type": "prefill", "password": "", "otp": "", "otpExpiresAt": NSNull()]
        if let account = list.selected { fields["email"] = account.email }
        send(fields)
        fillPassword(in: phase)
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
        fillPassword(in: controller.phase)
    }

    @discardableResult
    private func fillPassword(in phase: LaunchController.Phase) -> Task<Void, Never>? {
        passwordGeneration += 1
        let generation = passwordGeneration
        let locked = list.selected.map(locks) ?? false
        let waits = list.selected.map(waitsForUnlock) ?? false
        launchUnlock = waits ? unlockMethod ?? .password : nil
        send(["type": "prefill", "pending": waits])
        fillTotp()
        if locked { return nil }
        guard let account = list.selected, account.savedPassword else { return nil }
        if phase != .ready {
            refillPending = true
            return nil
        }
        let secrets = secrets
        return Task {
            let result = await Task.detached { secrets.read(.password, of: account.id) }.value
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
        guard let account = list.selected, waitsForUnlock(account) else { return true }
        guard !unlocking else { return false }
        unlocking = true
        defer { unlocking = false }
        var filled = false
        await inOrder { filled = await self.unlockAndFill(account.id) }
        return filled
    }

    private func unlockAndFill(_ id: String) async -> Bool {
        guard let unlocker, let account = list.find(id) else { return false }
        switch await unlocker.unlock(reason: t("unlock.reason_login", ["name": account.label])) {
        case .refused: return false
        case .unavailable:
            openFields(
                of: account,
                because: .key("unlock.unavailable"))
            return false
        case .verified(let owner):
            let saved: Saved
            switch await read(account, as: owner) {
            case .success(let read): saved = read
            case .failure(let failure) where failure.kind == "sealed":
                openFields(
                    of: account,
                    because: .key("unlock.lost"))
                return false
            case .failure(let failure):
                self.failure = failure.message
                return false
            }
            // The prompt can stay up a while; by then another account or no login may be wanted.
            guard list.selectedID == account.id, controller.phase == .ready else { return false }
            var fill: [String: Any] = ["type": "prefill", "password": saved.password ?? ""]
            if let code = saved.totp.flatMap(secrets.previewTotp) {
                fill["otp"] = code.code
                fill["otpExpiresAt"] = code.expiresAt
            }
            send(fill)
            // Saved before 0.4.6, or while encrypting failed.
            if !account.sealed { await seal(account, saved) }
            return true
        }
    }

    /// Without a way to read the secrets the account must stay usable: open the fields, fill nothing.
    private func openFields(of account: Account, because notice: Message) {
        typing = account.id
        fillPassword()
        unlockNotice = notice
    }

    private struct Saved: Sendable {
        var password: String?
        var totp: String?
    }

    /// Runs changes to saved secrets one after another, so none sees another half done.
    private var lastChange: Task<Void, Never>?

    private func inOrder(_ change: @escaping @MainActor () async -> Void) async {
        let before = lastChange
        let task = Task {
            await before?.value
            await change()
        }
        lastChange = task
        await task.value
    }

    private var storedKey: Data? { settings?.string(forKey: Self.vaultKey).flatMap { Data(base64Encoded: $0) } }

    /// An account's saved secrets; the failure kind is "sealed" when they cannot be decrypted.
    private func read(_ account: Account, as owner: Owner) async -> Result<Saved, SecretFailure> {
        let (secrets, vault, key) = (secrets, vault, storedKey)
        return await Task.detached {
            func value(_ secret: Secret) -> Result<String?, SecretFailure> {
                guard account.sealed else { return secrets.read(secret, of: account.id) }
                return secrets.read(secret.sealed, of: account.id).flatMap { sealed in
                    guard let sealed, let key, let value = try? vault.open(sealed, with: key, as: owner) else {
                        return .failure(SecretFailure(kind: "sealed"))
                    }
                    return .success(value)
                }
            }
            return value(.password).flatMap { password in
                value(.totp).map { Saved(password: password, totp: $0) }
            }
        }.value
    }

    /// Encrypts with the key other secrets already use, else a new one: an unused one may be dead.
    private func encrypt(_ values: [String]) async -> [String]? {
        let (vault, stored, inUse) = (vault, storedKey, list.here.contains(where: \.sealed))
        let done: (Data, [String])? = await Task.detached {
            guard let key = inUse ? stored : try? vault.makeKey(),
                let sealed = try? values.map({ try vault.seal($0, with: key) })
            else { return nil }
            return (key, sealed)
        }.value
        guard let done else {
            failure = SecretFailure(kind: "seal").message
            return nil
        }
        settings?.set(done.0.base64EncodedString(), forKey: Self.vaultKey)
        return done.1
    }

    /// Replaces an account's readable secrets by encrypted ones, written before the others go.
    private func seal(_ account: Account, _ saved: Saved) async {
        guard let password = saved.password, let totp = saved.totp, let sealed = await encrypt([password, totp])
        else { return }
        let secrets = secrets
        let written = await Task.detached {
            secrets.write(sealed[0], as: .sealedPassword, of: account.id)
                .flatMap { secrets.write(sealed[1], as: .sealedTotp, of: account.id) }
        }.value
        guard record(written, then: { $0.setSealed(account.id, true) }) else { return }
        await delete([.password, .totp], of: account.id)
    }

    /// Encrypts the account once it needs unlocking and is not encrypted yet.
    private func sealIfLocked(_ id: String) async {
        guard let account = list.find(id), locks(account), !account.sealed else { return }
        switch await read(account, as: Owner()) {
        case .success(let saved): await seal(account, saved)
        case .failure(let failure): self.failure = failure.message
        }
    }

    /// Asks the owner, then stores the accounts' secrets readable again. False leaves them encrypted.
    private func unseal(_ accounts: [Account], reason: String) async -> Bool {
        guard !accounts.isEmpty else { return true }
        guard let unlocker else { return false }
        switch await unlocker.unlock(reason: reason) {
        case .refused: return false
        case .unavailable:
            offersForget = true
            return false
        case .verified(let owner):
            for account in accounts {
                switch await read(account, as: owner) {
                case .success(let saved):
                    let secrets = secrets
                    let written = await Task.detached {
                        secrets.write(saved.password ?? "", as: .password, of: account.id)
                            .flatMap { secrets.write(saved.totp ?? "", as: .totp, of: account.id) }
                    }.value
                    guard record(written, then: { $0.setSealed(account.id, false) }) else { return false }
                    await delete([.sealedPassword, .sealedTotp], of: account.id)
                case .failure(let failure):
                    if failure.kind == "sealed" { offersForget = true } else { self.failure = failure.message }
                    return false
                }
            }
            return true
        }
    }

    /// The 帳號 settings switch. Turning it off asks the owner first when it has to decrypt.
    public func setUnlockFirst(_ on: Bool) async {
        await inOrder { [self] in
            guard on != unlockFirst else { return }
            if !on {
                let sealed = list.here.filter(\.sealed)
                guard await unseal(sealed, reason: t("unlock.reason_off")) else { return }
            }
            switchUnlocking(on)
            if on { for account in list.here { await sealIfLocked(account.id) } }
        }
    }

    /// Turns unlocking off when the encrypted secrets cannot be read, and forgets those.
    public func forgetSealed() async {
        await inOrder { [self] in
            for account in list.here where account.sealed {
                list.setSavedPassword(account.id, false)
                list.setSavedTotp(account.id, false)
                list.setSealed(account.id, false)
                await delete([.sealedPassword, .sealedTotp], of: account.id)
            }
            settings?.set(nil, forKey: Self.vaultKey)
            switchUnlocking(false)
        }
    }

    private func switchUnlocking(_ on: Bool) {
        unlockFirst = on
        settings?.set(on, forKey: Self.unlockKey)
        refill()
    }

    private func delete(_ kinds: [Secret], of id: String) async {
        let secrets = secrets
        for result in await Task.detached(operation: { kinds.map { secrets.delete($0, of: id) } }).value {
            record(result) { _ in }
        }
    }

    /// The code for a key typed into the account sheet, to compare with the phone's.
    public func previewTotp(_ key: String) -> OneTimeCode? { secrets.previewTotp(key) }

    /// 新增帳號. An empty password or a nil key saves none.
    public func add(name: String, email: String, password: String, totpKey: String?) async {
        let id = list.add(name: name, email: email).id
        if !password.isEmpty { await store(password, as: .password, for: id) }
        if let totpKey { await store(totpKey, as: .totp, for: id) }
        refill(ifPicked: id)
    }

    public func rename(_ id: String, name: String, email: String) {
        list.edit(id, name: name, email: email)
        refill(ifPicked: id)
    }

    /// Updates the saved password: an empty one keeps it, nil forgets it.
    public func setPassword(_ id: String, _ password: String?) async {
        if password?.isEmpty == true { return }
        await store(password, as: .password, for: id)
        refill(ifPicked: id)
    }

    /// Updates the saved one-time password key; nil forgets it.
    public func setTotpKey(_ id: String, _ key: String?) async {
        await store(key, as: .totp, for: id)
        refill(ifPicked: id)
    }

    private func refill(ifPicked id: String) {
        if list.selectedID == id { refill() }
    }

    /// Saves a secret, or forgets it for nil. An encrypted account keeps the other one encrypted
    /// only while both are saved, since one alone fills in without asking.
    private func store(_ value: String?, as secret: Secret, for id: String) async {
        await inOrder { [self] in
            guard let account = list.find(id) else { return }
            let mark: (AccountList) -> Void = {
                if secret == .password { $0.setSavedPassword(id, value != nil) } else { $0.setSavedTotp(id, value != nil) }
            }
            let secrets = secrets
            guard let value else {
                if account.sealed {
                    // Lower case for English, where it stands in the middle of a sentence.
                    let other = t(secret == .password ? "totp.key_label" : "account.password").lowercased()
                    let reason = t("unlock.reason_keep", ["name": account.label, "other": other])
                    guard await unseal([account], reason: reason) else { return }
                }
                record(await Task.detached { secrets.delete(secret, of: id) }.value, then: mark)
                return
            }
            if account.sealed {
                guard let sealed = await encrypt([value]) else { return }
                record(await Task.detached { secrets.write(sealed[0], as: secret.sealed, of: id) }.value, then: mark)
                return
            }
            record(await Task.detached { secrets.write(value, as: secret, of: id) }.value, then: mark)
            await sealIfLocked(id)
        }
    }

    public func remove(_ id: String) async {
        await inOrder { [self] in
            guard let account = list.find(id) else { return }
            let selected = list.selectedID == id
            list.remove(id)
            if selected {
                typing = nil
                fillSelection(in: controller.phase)
            }
            if account.savedPassword { await delete([account.sealed ? .sealedPassword : .password], of: id) }
            if account.savedTotp { await delete([account.sealed ? .sealedTotp : .totp], of: id) }
        }
    }

    @discardableResult
    private func record(_ result: Result<Void, SecretFailure>, then mark: (AccountList) -> Void) -> Bool {
        switch result {
        case .success:
            mark(list)
            return true
        case .failure(let failure):
            self.failure = failure.message
            return false
        }
    }
}
