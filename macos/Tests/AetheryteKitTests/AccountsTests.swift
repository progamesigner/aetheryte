import XCTest

@testable import AetheryteKit

/// Remembers passwords in memory; `failing` makes every call fail with that kind.
final class FakeSecrets: SecretAPI, @unchecked Sendable {
    private let lock = NSLock()
    private var passwords: [String: String] = [:]
    var failing: String?
    /// Holds password reads until left, so a test can act while one is in flight.
    let reads = DispatchGroup()

    func password(account: String) -> Result<String?, SecretFailure> {
        reads.wait()
        return lock.withLock { failing.map { .failure(SecretFailure(kind: $0)) } ?? .success(passwords[account]) }
    }

    func setPassword(account: String, _ password: String) -> Result<Void, SecretFailure> {
        lock.withLock {
            if let failing { return .failure(SecretFailure(kind: failing)) }
            passwords[account] = password
            return .success(())
        }
    }

    func deletePassword(account: String) -> Result<Void, SecretFailure> {
        lock.withLock {
            if let failing { return .failure(SecretFailure(kind: failing)) }
            passwords[account] = nil
            return .success(())
        }
    }

    var stored: [String: String] { lock.withLock { passwords } }

    private var keys: [String: String] = [:]
    var storedKeys: [String: String] { lock.withLock { keys } }

    func totpCode(account: String) -> Result<OneTimeCode?, SecretFailure> {
        lock.withLock { .success(keys[account].map { _ in OneTimeCode(code: "123456", expiresAt: 0) }) }
    }

    func previewTotp(_ key: String) -> OneTimeCode? {
        key.hasPrefix("GOOD") ? OneTimeCode(code: "654321", expiresAt: 0) : nil
    }

    func setTotp(account: String, _ key: String) -> Result<Void, SecretFailure> {
        lock.withLock {
            if let failing { return .failure(SecretFailure(kind: failing)) }
            keys[account] = key
            return .success(())
        }
    }

    func deleteTotp(account: String) -> Result<Void, SecretFailure> {
        lock.withLock {
            if let failing { return .failure(SecretFailure(kind: failing)) }
            keys[account] = nil
            return .success(())
        }
    }
}

/// Answers every unlock with `answer` and counts the prompts.
final class FakeUnlocker: Unlocker, @unchecked Sendable {
    var answer = UnlockResult.verified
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
        XCTAssertEqual(model.failure, "找不到鑰匙圈，無法讀取或儲存密碼。")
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
        XCTAssertFalse(AccountsModel.wantsCode(.conflict([], afterGame: true)))
        XCTAssertEqual(OneTimeCode(code: "012345", expiresAt: 0).spaced, "012 345")
    }

    /// A model whose controller is ready to log in, with one account that saved a password and key.
    private func lockedSetup(secrets: FakeSecrets = FakeSecrets()) async throws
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
            secrets: secrets, controller: controller, unlocker: unlocker, settings: root)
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
        model.unlockFirst = true
        secrets.reads.leave()
        await reading?.value
        XCTAssertFalse(sent.contains { $0["password"] as? String == "hunter2" })
    }

    func testALockedAccountFillsItsSecretsOnlyAfterUnlockingAtLaunch() async throws {
        let (model, unlocker, root) = try await lockedSetup()
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        model.unlockFirst = true
        XCTAssertEqual(root.object(forKey: "unlockBeforeLogin") as? Bool, true)
        await model.fillPassword()?.value
        XCTAssertEqual(model.launchUnlock, .touchID)
        let picked = try XCTUnwrap(model.list.selected)
        XCTAssertFalse(model.locks(Account(id: "x", region: "tw", name: "", email: "", savedPassword: true)))
        XCTAssertTrue(model.locks(picked))
        XCTAssertTrue(sent.contains { $0["pending"] as? Bool == true })
        XCTAssertFalse(sent.contains { $0["password"] as? String == "hunter2" || $0["otp"] as? String == "123456" })

        unlocker.answer = .refused
        let refused = await model.unlockForLaunch()
        XCTAssertFalse(refused)
        XCTAssertFalse(sent.contains { $0["password"] as? String == "hunter2" })

        unlocker.answer = .verified
        let unlocked = await model.unlockForLaunch()
        XCTAssertTrue(unlocked)
        XCTAssertEqual(sent.last?["password"] as? String, "hunter2")
        XCTAssertEqual(sent.last?["otp"] as? String, "123456")
        XCTAssertEqual(unlocker.asked, 2)
    }

    func testWhenTheMacCannotAskTheFieldsOpenWithNothingFilledIn() async throws {
        let (model, unlocker, _) = try await lockedSetup()
        var sent: [[String: Any]] = []
        model.send = { sent.append($0) }
        model.unlockFirst = true
        unlocker.answer = .unavailable
        let first = await model.unlockForLaunch()
        XCTAssertFalse(first)
        XCTAssertEqual(sent.last?["pending"] as? Bool, false)
        XCTAssertNil(model.launchUnlock)
        XCTAssertNotNil(model.unlockNotice)
        XCTAssertFalse(sent.contains { $0["password"] as? String == "hunter2" || $0["otp"] as? String == "123456" })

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
}
