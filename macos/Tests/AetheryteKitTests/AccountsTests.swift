import CryptoKit
import LocalAuthentication
import XCTest

@testable import AetheryteKit

/// Remembers secrets in memory; `failing` makes every change and password read fail with that kind.
final class FakeSecrets: SecretAPI, @unchecked Sendable {
    private let lock = NSLock()
    private var kept: [Secret: [String: String]] = [:]
    var failing: String?
    /// Holds password reads until left, so a test can act while one is in flight.
    let reads = DispatchGroup()

    func read(_ secret: Secret, of account: String) -> Result<String?, SecretFailure> {
        reads.wait()
        return lock.withLock {
            failing.map { .failure(SecretFailure(kind: $0)) } ?? .success(kept[secret]?[account])
        }
    }

    func write(_ value: String, as secret: Secret, of account: String) -> Result<Void, SecretFailure> {
        change { $0[secret, default: [:]][account] = value }
    }

    func delete(_ secret: Secret, of account: String) -> Result<Void, SecretFailure> {
        change { $0[secret, default: [:]][account] = nil }
    }

    private func change(_ body: (inout [Secret: [String: String]]) -> Void) -> Result<Void, SecretFailure> {
        lock.withLock {
            if let failing { return .failure(SecretFailure(kind: failing)) }
            body(&kept)
            return .success(())
        }
    }

    func all(_ secret: Secret) -> [String: String] { lock.withLock { kept[secret] ?? [:] } }
    var stored: [String: String] { all(.password) }
    var storedKeys: [String: String] { all(.totp) }

    func totpCode(account: String) -> Result<OneTimeCode?, SecretFailure> {
        .success(storedKeys[account].map { _ in OneTimeCode(code: "123456", expiresAt: 0) })
    }

    func previewTotp(_ key: String) -> OneTimeCode? {
        key.hasPrefix("GOOD") ? OneTimeCode(code: "654321", expiresAt: 0) : nil
    }
}

/// Marks what it sealed with the key's number; `lost` makes every key useless.
final class FakeVault: SecretVault, @unchecked Sendable {
    struct Lost: Error {}
    var lost = false
    private(set) var made = 0

    func makeKey() throws -> Data {
        if lost { throw Lost() }
        made += 1
        return Data("key\(made)".utf8)
    }

    func seal(_ value: String, with key: Data) throws -> String {
        if lost { throw Lost() }
        return "\(String(decoding: key, as: UTF8.self))|" + String(value.reversed())
    }

    func open(_ sealed: String, with key: Data, as owner: Owner) throws -> String {
        let parts = sealed.split(separator: "|")
        guard !lost, parts.count == 2, parts[0] == String(decoding: key, as: UTF8.self) else { throw Lost() }
        return String(parts[1].reversed())
    }
}

/// Answers every unlock with `answer` and counts the prompts.
final class FakeUnlocker: Unlocker, @unchecked Sendable {
    var answer = UnlockResult.verified(Owner())
    private(set) var asked = 0

    func method() -> UnlockMethod? { .touchID }

    func unlock(reason: String) async -> UnlockResult {
        asked += 1
        return answer
    }
}

@MainActor
final class AccountsTests: XCTestCase {
    func testMovesPre040SettingsUnderTaiwanOnce() {
        let root = MemorySettings()
        root.set("/Game", forKey: "gameDir")
        root.set("main", forKey: "profile")
        root.set("dark", forKey: "theme")
        RegionSettings.moveLegacy(root)

        let taiwan = RegionSettings(root: root, region: RegionSettings.taiwan)
        XCTAssertEqual(taiwan.string(forKey: "gameDir"), "/Game")
        XCTAssertEqual(taiwan.string(forKey: "profile"), "main")
        XCTAssertNil(root.string(forKey: "gameDir"))
        XCTAssertEqual(root.string(forKey: "theme"), "dark")

        // Something written at the top again later never overrides Taiwan's own settings.
        root.set("/Other", forKey: "gameDir")
        RegionSettings.moveLegacy(root)
        XCTAssertEqual(taiwan.string(forKey: "gameDir"), "/Game")
    }

    func testTheWineArchitectureStaysLauncherWide() {
        let root = MemorySettings()
        root.set("arm64_fex", forKey: "wineArch")
        root.set("/Game", forKey: "gameDir")
        RegionSettings.moveLegacy(root)
        let controller = LaunchController(
            core: FakeCore(), defaults: RegionSettings(root: root, region: "tw"), appDefaults: root,
            dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"),
            layout: LaunchControllerTests.layout(profiles: URL(fileURLWithPath: "/tmp/profiles")))
        XCTAssertEqual(controller.arch, .arm64Fex)
        XCTAssertEqual(controller.gameDir, "/Game")
        controller.arch = .x86_64Rosetta
        XCTAssertEqual(root.string(forKey: "wineArch"), MacArch.x86_64Rosetta.rawValue)
    }

    func testRegionsKeepTheirOwnSettings() {
        let root = MemorySettings()
        let taiwan = RegionSettings(root: root, region: "tw")
        let global = RegionSettings(root: root, region: "global")
        taiwan.set("a", forKey: "gameDir")
        global.set("b", forKey: "gameDir")
        taiwan.set(nil, forKey: "gameDir")
        XCTAssertNil(taiwan.string(forKey: "gameDir"))
        XCTAssertEqual(global.string(forKey: "gameDir"), "b")
    }

    func testAddsEditsPicksAndRemovesAccountsWithinTheRegion() {
        let root = MemorySettings()
        let list = AccountList(root: root, region: RegionSettings(root: root, region: "tw"), code: "tw")
        let main = list.add(name: " 主帳號 ", email: "a@example.com ")
        let alt = list.add(name: "", email: "b@example.com")
        XCTAssertEqual(main.label, "主帳號")
        XCTAssertEqual(list.selected?.label, "b@example.com")

        list.edit(main.id, name: "", email: "new@example.com")
        list.setSavedPassword(main.id, true)
        XCTAssertEqual(
            list.find(main.id),
            Account(id: main.id, region: "tw", name: "", email: "new@example.com", savedPassword: true))
        list.select(main.id)
        XCTAssertEqual(list.selectedID, main.id)
        list.select("missing")
        XCTAssertEqual(list.selectedID, main.id)

        var stored = root.object(forKey: "accounts") as! [[String: Any]]
        stored.append(["id": "g", "region": "global", "email": "g@example.com"])
        root.set(stored, forKey: "accounts")
        let reloaded = AccountList(root: root, region: RegionSettings(root: root, region: "tw"), code: "tw")
        XCTAssertEqual(reloaded.here.count, 2)

        reloaded.remove(main.id)
        XCTAssertNil(reloaded.selected)
        XCTAssertEqual(reloaded.here.map(\.id), [alt.id])
        XCTAssertEqual((root.object(forKey: "accounts") as! [[String: Any]]).count, 2)
    }

    func testRemembersALoginByEmailOnceAndPicksIt() throws {
        let root = MemorySettings()
        let list = AccountList(root: root, region: RegionSettings(root: root, region: "tw"), code: "tw")
        list.remember(email: " ")
        XCTAssertEqual(list.here, [])

        list.remember(email: " a@example.com ")
        let first = try XCTUnwrap(list.selected)
        XCTAssertEqual(first, Account(id: first.id, region: "tw", name: "", email: "a@example.com", savedPassword: false))

        list.edit(first.id, name: "主帳號", email: "a@example.com")
        list.setSavedPassword(first.id, true)
        list.remember(email: "b@example.com")
        XCTAssertEqual(list.selected?.email, "b@example.com")
        list.remember(email: "A@Example.com")
        XCTAssertEqual(list.here.count, 2)
        XCTAssertEqual(
            list.selected,
            Account(id: first.id, region: "tw", name: "主帳號", email: "a@example.com", savedPassword: true))
    }

    private func model(root: MemorySettings, secrets: FakeSecrets) -> AccountsModel {
        AccountsModel(
            list: AccountList(root: root, region: RegionSettings(root: root, region: "tw"), code: "tw"),
            secrets: secrets,
            controller: LaunchController(
                core: FakeCore(), defaults: MemorySettings(), dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"),
                layout: LaunchControllerTests.layout(profiles: URL(fileURLWithPath: "/tmp/profiles"))))
    }

    func testAddingSavesOnlyTheSecretsFilledIn() async throws {
        let root = MemorySettings()
        let secrets = FakeSecrets()
        let model = model(root: root, secrets: secrets)

        await model.add(name: "", email: "bare@example.com", password: "", totpKey: nil)
        let bare = try XCTUnwrap(model.list.selected)
        XCTAssertFalse(bare.savedPassword || bare.savedTotp)
        XCTAssertEqual(secrets.stored, [:])
        XCTAssertEqual(secrets.storedKeys, [:])

        await model.add(name: "主帳號", email: "a@example.com", password: "hunter2", totpKey: "GOOD")
        let full = try XCTUnwrap(model.list.selected)
        XCTAssertTrue(full.savedPassword && full.savedTotp)
        XCTAssertEqual(secrets.stored, [full.id: "hunter2"])
        XCTAssertEqual(secrets.storedKeys, [full.id: "GOOD"])
        let settings = String(describing: root.object(forKey: "accounts"))
        XCTAssertFalse(settings.contains("hunter2") || settings.contains("GOOD"))
    }

    func testEachPartOfAnAccountChangesOnItsOwn() async throws {
        let secrets = FakeSecrets()
        let model = model(root: MemorySettings(), secrets: secrets)
        await model.add(name: "", email: "a@example.com", password: "hunter2", totpKey: "GOOD")
        let id = try XCTUnwrap(model.list.selectedID)

        model.rename(id, name: "主帳號", email: "b@example.com")
        XCTAssertEqual(
            model.list.find(id),
            Account(id: id, region: "tw", name: "主帳號", email: "b@example.com", savedPassword: true, savedTotp: true))
        XCTAssertEqual(secrets.stored, [id: "hunter2"])
        XCTAssertEqual(secrets.storedKeys, [id: "GOOD"])

        await model.setPassword(id, "new")
        XCTAssertEqual(secrets.stored, [id: "new"])
        // An empty field keeps the saved password.
        await model.setPassword(id, "")
        XCTAssertEqual(secrets.stored, [id: "new"])
        XCTAssertEqual(model.list.find(id)?.savedPassword, true)
        XCTAssertEqual(secrets.storedKeys, [id: "GOOD"])

        await model.setTotpKey(id, "GOOD2")
        XCTAssertEqual(secrets.storedKeys, [id: "GOOD2"])
        XCTAssertEqual(secrets.stored, [id: "new"])

        await model.setPassword(id, nil)
        XCTAssertEqual(secrets.stored, [:])
        XCTAssertEqual(model.list.find(id)?.savedPassword, false)
        XCTAssertEqual(model.list.find(id)?.savedTotp, true)

        await model.setTotpKey(id, nil)
        XCTAssertEqual(secrets.storedKeys, [:])
        XCTAssertEqual(
            model.list.find(id),
            Account(id: id, region: "tw", name: "主帳號", email: "b@example.com", savedPassword: false))
    }

    func testAKeychainFailureIsShownAndMarksNothingSaved() async throws {
        let secrets = FakeSecrets()
        let model = model(root: MemorySettings(), secrets: secrets)
        await model.add(name: "", email: "a@example.com", password: "", totpKey: nil)
        let id = try XCTUnwrap(model.list.selectedID)
        secrets.failing = "unavailable"
        await model.setPassword(id, "x")
        await model.setTotpKey(id, "GOOD")
        XCTAssertEqual(model.list.find(id)?.savedPassword, false)
        XCTAssertEqual(model.list.find(id)?.savedTotp, false)
        XCTAssertEqual(model.failure, .key("secrets.missing"))
    }

    func testRemovingAnAccountRemovesItsSecrets() async throws {
        let secrets = FakeSecrets()
        let model = model(root: MemorySettings(), secrets: secrets)
        await model.add(name: "", email: "a@example.com", password: "hunter2", totpKey: "GOOD")
        await model.remove(try XCTUnwrap(model.list.selectedID))
        XCTAssertEqual(secrets.stored, [:])
        XCTAssertEqual(secrets.storedKeys, [:])
    }

    func testCodesStopOnceALoginIsSent() {
        XCTAssertTrue(AccountsModel.wantsCode(.ready))
        XCTAssertTrue(AccountsModel.wantsCode(.patching))
        XCTAssertTrue(AccountsModel.wantsCode(.failed("x")))
        XCTAssertFalse(AccountsModel.wantsCode(.loggingIn))
        XCTAssertFalse(AccountsModel.wantsCode(.gameRunning(pid: nil)))
        XCTAssertFalse(AccountsModel.wantsCode(.conflict(SyncConflict(revision: "first", files: []), afterGame: true)))
        XCTAssertEqual(OneTimeCode(code: "012345", expiresAt: 0).spaced, "012 345")
    }

    /// A model whose controller is ready to log in, with one account that saved a password and key.
    private func lockedSetup(secrets: FakeSecrets = FakeSecrets(), vault: FakeVault = FakeVault()) async throws
        -> (AccountsModel, FakeUnlocker, MemorySettings)
    {
        let root = MemorySettings()
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        let game = dir.appendingPathComponent("game")
        try FileManager.default.createDirectory(at: game, withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: game.appendingPathComponent("ffxiv_dx11.exe").path, contents: Data())
        let controller = LaunchController(
            core: FakeCore(), defaults: MemorySettings(), dataDir: URL(fileURLWithPath: "/tmp/aetheryte-data"),
            layout: LaunchControllerTests.layout(profiles: URL(fileURLWithPath: "/tmp/profiles")))
        controller.gameDir = dir.path
        controller.start(arguments: [])
        for _ in 0..<200 where controller.phase != .ready { try await Task.sleep(nanoseconds: 10_000_000) }
        XCTAssertEqual(controller.phase, .ready)
        controller.pageReady(recaptchaLoaded: true)

        let unlocker = FakeUnlocker()
        let model = AccountsModel(
            list: AccountList(root: root, region: RegionSettings(root: root, region: "tw"), code: "tw"),
            secrets: secrets, controller: controller, unlocker: unlocker, vault: vault, settings: root)
        await model.add(name: "", email: "a@example.com", password: "hunter2", totpKey: "GOOD")
        return (model, unlocker, root)
    }

    func testTurningUnlockingOnDropsAPasswordStillBeingRead() async throws {
        let secrets = FakeSecrets()
        let (model, _, _) = try await lockedSetup(secrets: secrets)
        secrets.reads.enter()
        let reading = model.fillPassword()
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        let turningOn = Task { await model.setUnlockFirst(true) }
        while !model.unlockFirst { await Task.yield() }
        secrets.reads.leave()
        await turningOn.value
        await reading?.value
        XCTAssertFalse(sent.contains { $0["password"] as? String == "hunter2" })
    }

    func testALockedAccountFillsItsSecretsOnlyAfterUnlockingAtLaunch() async throws {
        let (model, unlocker, root) = try await lockedSetup()
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        await model.setUnlockFirst(true)
        XCTAssertEqual(root.object(forKey: "unlockBeforeLogin") as? Bool, true)
        await model.fillPassword()?.value
        XCTAssertEqual(model.launchUnlock, .touchID)
        let picked = try XCTUnwrap(model.list.selected)
        XCTAssertFalse(model.locks(Account(id: "x", region: "tw", name: "", email: "", savedPassword: true)))
        XCTAssertTrue(model.locks(picked))
        XCTAssertTrue(sent.contains { $0["pending"] as? Bool == true })
        XCTAssertFalse(sent.contains { $0["password"] as? String == "hunter2" || $0["otp"] as? String == "654321" })

        unlocker.answer = .refused
        let refused = await model.unlockForLaunch()
        XCTAssertFalse(refused)
        XCTAssertFalse(sent.contains { $0["password"] as? String == "hunter2" })

        unlocker.answer = .verified(Owner())
        let unlocked = await model.unlockForLaunch()
        XCTAssertTrue(unlocked)
        XCTAssertEqual(sent.last?["password"] as? String, "hunter2")
        XCTAssertEqual(sent.last?["otp"] as? String, "654321")
        XCTAssertEqual(unlocker.asked, 2)
    }

    func testWhenTheMacCannotAskTheFieldsOpenWithNothingFilledIn() async throws {
        let (model, unlocker, _) = try await lockedSetup()
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        await model.setUnlockFirst(true)
        unlocker.answer = .unavailable
        let first = await model.unlockForLaunch()
        XCTAssertFalse(first)
        XCTAssertEqual(sent.last?["pending"] as? Bool, false)
        XCTAssertNil(model.launchUnlock)
        XCTAssertNotNil(model.unlockNotice)
        XCTAssertFalse(sent.contains { $0["password"] as? String == "hunter2" || $0["otp"] as? String == "654321" })

        // What was typed goes out without asking again, until the account is picked anew.
        let typed = await model.unlockForLaunch()
        XCTAssertTrue(typed)
        XCTAssertEqual(unlocker.asked, 1)
        model.refill()
        XCTAssertEqual(sent.last?["pending"] as? Bool, true)
    }

    func testWithUnlockingOffLaunchNeverAsks() async throws {
        let (model, unlocker, _) = try await lockedSetup()
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        await model.fillPassword()?.value
        XCTAssertTrue(sent.contains { $0["pending"] as? Bool == false })
        XCTAssertNil(model.launchUnlock)
        XCTAssertTrue(sent.contains { $0["password"] as? String == "hunter2" })
        let launched = await model.unlockForLaunch()
        XCTAssertTrue(launched)
        XCTAssertEqual(unlocker.asked, 0)
    }

    private func assertSealed(_ id: String, _ model: AccountsModel, _ secrets: FakeSecrets, key: Int = 1) {
        XCTAssertEqual(model.list.find(id)?.sealed, true)
        XCTAssertEqual(secrets.stored, [:])
        XCTAssertEqual(secrets.storedKeys, [:])
        XCTAssertEqual(secrets.all(.sealedPassword)[id], "key\(key)|2retnuh")
        XCTAssertEqual(secrets.all(.sealedTotp)[id], "key\(key)|DOOG")
    }

    func testTurningUnlockingOnEncryptsWithoutAskingAndOffDecryptsAfterAsking() async throws {
        let secrets = FakeSecrets()
        let (model, unlocker, root) = try await lockedSetup(secrets: secrets)
        let id = try XCTUnwrap(model.list.selectedID)
        await model.add(name: "", email: "b@example.com", password: "plain", totpKey: nil)
        let other = try XCTUnwrap(model.list.selectedID)

        await model.setUnlockFirst(true)
        XCTAssertEqual(unlocker.asked, 0)
        XCTAssertEqual(model.list.find(id)?.sealed, true)
        XCTAssertEqual(secrets.stored, [other: "plain"], "it fills in without asking, so it stays readable")
        XCTAssertEqual(secrets.storedKeys, [:])

        unlocker.answer = .refused
        await model.setUnlockFirst(false)
        XCTAssertTrue(model.unlockFirst)
        XCTAssertEqual(model.list.find(id)?.sealed, true)

        unlocker.answer = .verified(Owner())
        await model.setUnlockFirst(false)
        XCTAssertFalse(model.unlockFirst)
        XCTAssertEqual(root.object(forKey: "unlockBeforeLogin") as? Bool, false)
        XCTAssertEqual(model.list.find(id)?.sealed, false)
        XCTAssertEqual(secrets.stored, [id: "hunter2", other: "plain"])
        XCTAssertEqual(secrets.storedKeys, [id: "GOOD"])
        XCTAssertEqual(secrets.all(.sealedPassword), [:])
        XCTAssertEqual(secrets.all(.sealedTotp), [:])
    }

    func testSecretsSavedBefore046AreEncryptedAtTheNextUnlock() async throws {
        let secrets = FakeSecrets()
        let vault = FakeVault()
        let (model, _, _) = try await lockedSetup(secrets: secrets, vault: vault)
        let id = try XCTUnwrap(model.list.selectedID)
        vault.lost = true
        await model.setUnlockFirst(true)
        XCTAssertEqual(model.list.find(id)?.sealed, false)
        XCTAssertEqual(secrets.stored, [id: "hunter2"], "nothing is lost when encrypting fails")

        vault.lost = false
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        let unlocked = await model.unlockForLaunch()
        XCTAssertTrue(unlocked)
        XCTAssertEqual(sent.last?["password"] as? String, "hunter2")
        assertSealed(id, model, secrets)
    }

    func testChangingOneSecretKeepsBothEncryptedAndForgettingOneDecryptsTheOther() async throws {
        let secrets = FakeSecrets()
        let (model, unlocker, _) = try await lockedSetup(secrets: secrets)
        let id = try XCTUnwrap(model.list.selectedID)
        await model.setUnlockFirst(true)
        await model.setPassword(id, "new")
        XCTAssertEqual(secrets.all(.sealedPassword), [id: "key1|wen"])
        XCTAssertEqual(secrets.stored, [:])
        XCTAssertEqual(unlocker.asked, 0)

        unlocker.answer = .refused
        await model.setTotpKey(id, nil)
        XCTAssertEqual(model.list.find(id)?.savedTotp, true)
        XCTAssertEqual(secrets.all(.sealedTotp), [id: "key1|DOOG"])

        unlocker.answer = .verified(Owner())
        await model.setTotpKey(id, nil)
        XCTAssertEqual(model.list.find(id)?.savedTotp, false)
        XCTAssertEqual(model.list.find(id)?.sealed, false)
        XCTAssertEqual(secrets.stored, [id: "new"])
        XCTAssertEqual(secrets.storedKeys, [:])
        XCTAssertEqual(secrets.all(.sealedPassword), [:])
        XCTAssertEqual(secrets.all(.sealedTotp), [:])

        // Saving a key again makes it an account that unlocks, so both are encrypted again.
        await model.setTotpKey(id, "GOOD")
        XCTAssertEqual(secrets.all(.sealedPassword), [id: "key2|wen"])
        XCTAssertEqual(secrets.stored, [:])
    }

    func testALostKeyOpensTheFieldsAndUnlockingCanBeTurnedOffWithoutTheSecrets() async throws {
        let secrets = FakeSecrets()
        let vault = FakeVault()
        let (model, _, root) = try await lockedSetup(secrets: secrets, vault: vault)
        let id = try XCTUnwrap(model.list.selectedID)
        await model.setUnlockFirst(true)
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        vault.lost = true
        let launched = await model.unlockForLaunch()
        XCTAssertFalse(launched)
        XCTAssertNotNil(model.unlockNotice)
        XCTAssertEqual(sent.last?["pending"] as? Bool, false)
        XCTAssertEqual(secrets.all(.sealedPassword).count, 1, "nothing is removed without asking")

        await model.setUnlockFirst(false)
        XCTAssertTrue(model.unlockFirst && model.offersForget)
        await model.forgetSealed()
        XCTAssertFalse(model.unlockFirst)
        XCTAssertNil(root.object(forKey: "unlockKey"))
        XCTAssertEqual(
            model.list.find(id), Account(id: id, region: "tw", name: "", email: "a@example.com", savedPassword: false))
        XCTAssertEqual(secrets.all(.sealedPassword), [:])
        XCTAssertEqual(secrets.all(.sealedTotp), [:])

        vault.lost = false
        await model.setPassword(id, "hunter2")
        await model.setTotpKey(id, "GOOD")
        await model.setUnlockFirst(true)
        assertSealed(id, model, secrets, key: 2)
    }

    func testRemovingAnEncryptedAccountRemovesItsSecretsWithoutAsking() async throws {
        let secrets = FakeSecrets()
        let (model, unlocker, _) = try await lockedSetup(secrets: secrets)
        await model.setUnlockFirst(true)
        XCTAssertNotNil(model.launchUnlock)
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        await model.remove(try XCTUnwrap(model.list.selectedID))
        XCTAssertNil(model.launchUnlock)
        XCTAssertEqual(sent.compactMap { $0["pending"] as? Bool }, [false])
        XCTAssertEqual(sent.compactMap { $0["password"] as? String }, [""])
        XCTAssertEqual(sent.compactMap { $0["otp"] as? String }, [""])
        XCTAssertTrue(sent.contains { $0["otpExpiresAt"] is NSNull })
        XCTAssertTrue(sent.allSatisfy { $0["type"] as? String == "prefill" && $0["email"] == nil })
        XCTAssertEqual(secrets.all(.sealedPassword), [:])
        XCTAssertEqual(secrets.all(.sealedTotp), [:])
        XCTAssertEqual(unlocker.asked, 0)
    }

    func testRemovingAnotherAccountLeavesManualEditsAlone() async throws {
        let (model, _, _) = try await lockedSetup()
        let first = try XCTUnwrap(model.list.selectedID)
        let second = model.list.add(name: "", email: "b@example.com")
        let third = model.list.add(name: "", email: "c@example.com")
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        await model.remove(first)
        XCTAssertEqual(model.list.selectedID, third.id)
        XCTAssertTrue(sent.isEmpty)
        await model.remove(third.id)
        XCTAssertNil(model.list.selectedID)
        XCTAssertEqual(sent.compactMap { $0["password"] as? String }, [""])
        sent.removeAll()
        await model.remove(second.id)
        XCTAssertTrue(sent.isEmpty)
    }

    /// Runs only where there is a Secure Enclave and a login password, as on a real Mac.
    func testTheSystemKeyEncryptsUnaskedAndRefusesToDecryptWithoutTheOwner() throws {
        let context = LAContext()
        try XCTSkipUnless(SecureEnclave.isAvailable && context.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil))
        context.interactionNotAllowed = true
        let vault = SystemVault()
        let key = try vault.makeKey()
        let sealed = try vault.seal("hunter2", with: key)
        XCTAssertNotEqual(sealed, try vault.seal("hunter2", with: key))
        XCTAssertFalse(Data(base64Encoded: sealed)!.range(of: Data("hunter2".utf8)) != nil)
        XCTAssertThrowsError(try vault.open(sealed, with: key, as: Owner(context: context)))
        XCTAssertThrowsError(try vault.seal("x", with: Data("not a key".utf8)))
    }
}
