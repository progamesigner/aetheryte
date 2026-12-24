import Foundation
import XCTest

@testable import AetheryteKit

private final class FakeUpdates: UpdateAPI, @unchecked Sendable {
    var found: UpdateInfo?
    var failure: String?
    var downloadOK = true
    var checks: [String] = []
    var downloads: [URL] = []

    func updateCheck(file: String) -> UpdateCheck {
        checks.append(file)
        if let failure { return .failed(failure) }
        return found.map(UpdateCheck.found) ?? .latest
    }

    func updateDownload(
        _ file: UpdateFile, to dest: URL, progress: @escaping @Sendable (UpdateProgress) -> Void
    ) -> CallResult {
        downloads.append(dest)
        progress(UpdateProgress(downloaded: file.size, total: file.size))
        return JSON.decode(CallResult.self, from: downloadOK ? #"{"ok":true}"# : #"{"ok":false,"error":"x"}"#)!
    }
}

private final class FakeReplacer: AppReplacer, @unchecked Sendable {
    var refusal: UpdateRefusal?
    var replaced: [(app: URL, new: URL, relaunch: Bool)] = []

    func prepare(zip: URL, version: String, into dir: URL) -> Result<URL, UpdateRefusal> {
        if let refusal { return .failure(refusal) }
        return .success(dir.appendingPathComponent("Aetheryte.app"))
    }

    func replace(_ app: URL, with new: URL, relaunch: Bool) {
        replaced.append((app, new, relaunch))
    }
}

@MainActor
final class UpdateModelTests: XCTestCase {
    private let release = UpdateInfo(
        version: "0.3.0", notesUrl: "https://example.com/v0.3.0",
        notes: ["en": ["New"], "zh-TW": ["新功能"]],
        file: UpdateFile(urls: ["https://example.com/a.zip"], size: 3_000_000, sha256: "ab"))
    private let app = URL(fileURLWithPath: "/Applications/Aetheryte.app")

    // 2026-12-20 14:32 in Taipei.
    private let now = Date(timeIntervalSince1970: 1_797_748_320)
    private var taipei: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 8 * 3600)!
        return calendar
    }

    private func model(
        _ core: FakeUpdates, _ replacer: FakeReplacer, app: URL? = nil, writable: Bool = true,
        settings: SettingsStore = MemorySettings(), at: Date? = nil
    ) -> UpdateModel {
        let time = at ?? now
        return UpdateModel(
            core: core, replacer: replacer, app: app ?? self.app,
            cache: URL(fileURLWithPath: NSTemporaryDirectory()), currentVersion: "0.2.0",
            settings: settings, now: { time }, writable: { _ in writable })
    }

    private func status(_ updates: UpdateModel) -> UpdateStatus {
        UpdateStatus.describe(updates, now: now, calendar: taipei)
    }

    func testAGoodCheckIsRememberedAcrossLaunches() async {
        let settings = MemorySettings()
        let updates = model(FakeUpdates(), FakeReplacer(), settings: settings)
        await updates.check()
        XCTAssertFalse(updates.checking)
        XCTAssertEqual(updates.lastChecked, now)
        XCTAssertEqual(status(updates).line, "已是最新版本 · 上次檢查：今天 14:32")
        let relaunched = model(FakeUpdates(), FakeReplacer(), settings: settings)
        XCTAssertEqual(relaunched.lastChecked, now)
    }

    func testAFailedCheckSaysWhyAndKeepsTheLastGoodOne() async {
        let settings = MemorySettings()
        await model(FakeUpdates(), FakeReplacer(), settings: settings, at: now.addingTimeInterval(-86_400)).check()
        let core = FakeUpdates()
        core.failure = "network"
        let updates = model(core, FakeReplacer(), settings: settings)
        await updates.check()
        XCTAssertEqual(updates.stage, .none)
        XCTAssertEqual(status(updates).line, "無法連線到更新伺服器 · 上次嘗試：今天 14:32")
        XCTAssertEqual(status(updates).detail, "上次成功檢查：昨天 14:32")
        XCTAssertTrue(status(updates).actionEnabled)

        core.failure = nil
        await updates.check()
        XCTAssertNil(updates.checkFailure)
        XCTAssertNil(status(updates).detail)
    }

    func testABuildWithoutKeysCannotCheck() async {
        let core = FakeUpdates()
        core.failure = "not_configured"
        let updates = model(core, FakeReplacer())
        await updates.check()
        XCTAssertEqual(status(updates).line, "這個版本沒有內建更新金鑰，不會檢查更新")
        XCTAssertFalse(status(updates).actionEnabled)
    }

    func testAFoundReleaseOpensTheUpdateInsteadOfCheckingAgain() async {
        let core = FakeUpdates()
        core.found = release
        let updates = model(core, FakeReplacer())
        await updates.check()
        XCTAssertEqual(status(updates).line, "有新版本 0.3.0 · 上次檢查：今天 14:32")
        XCTAssertEqual(status(updates).action, "查看更新")
        XCTAssertTrue(status(updates).opensUpdate)
        await updates.check()
        XCTAssertEqual(core.checks.count, 1)
    }

    func testTimesReadAsTodayYesterdayOrADate() {
        let minute: TimeInterval = 60
        // 00:05 today, 23:59 yesterday and 22:05 two days ago, Taipei time.
        XCTAssertEqual(UpdateStatus.timeLabel(now - (14 * 60 + 27) * minute, now: now, calendar: taipei), "今天 00:05")
        XCTAssertEqual(UpdateStatus.timeLabel(now - (14 * 60 + 33) * minute, now: now, calendar: taipei), "昨天 23:59")
        XCTAssertEqual(
            UpdateStatus.timeLabel(now - (40 * 60 + 27) * minute, now: now, calendar: taipei), "2026/12/18 22:05")
    }

    func testNoReleaseKeepsThePillHidden() async {
        let core = FakeUpdates()
        let updates = model(core, FakeReplacer())
        await updates.check()
        XCTAssertEqual(updates.stage, .none)
        XCTAssertEqual(core.checks, ["macos-arm64"])
    }

    func testAReleaseDownloadsAndWaitsForARestart() async {
        let core = FakeUpdates()
        core.found = release
        let replacer = FakeReplacer()
        let updates = model(core, replacer)
        await updates.check()
        XCTAssertEqual(updates.stage, .available(release))
        XCTAssertEqual(release.highlights(in: "zh-TW"), ["新功能"])
        XCTAssertEqual(release.highlights(in: "en"), ["New"])
        XCTAssertEqual(release.highlights(in: "ja"), ["New"], "a language without notes gets the first")

        await updates.download()
        guard case .ready(let info, let newApp) = updates.stage else {
            return XCTFail("expected ready, got \(updates.stage)")
        }
        XCTAssertEqual(info, release)
        XCTAssertEqual(newApp.lastPathComponent, "Aetheryte.app")
        XCTAssertEqual(core.downloads.first?.lastPathComponent, "aetheryte-0.3.0-macos-arm64.zip")
        XCTAssertTrue(replacer.replaced.isEmpty, "nothing installs before a restart or quit")
    }

    func testAFailedDownloadOrCheckOffersTheReleaseAgain() async {
        for failing in ["download", "prepare"] {
            let core = FakeUpdates()
            core.found = release
            core.downloadOK = failing != "download"
            let replacer = FakeReplacer()
            if failing == "prepare" { replacer.refusal = UpdateRefusal("壞掉了") }
            let updates = model(core, replacer)
            await updates.check()
            await updates.download()
            XCTAssertEqual(updates.stage, .available(release), failing)
            XCTAssertNotNil(updates.failure, failing)
        }
    }

    func testRestartAndQuitInstallOnlyOnce() async {
        let core = FakeUpdates()
        core.found = release
        let replacer = FakeReplacer()
        let updates = model(core, replacer)
        await updates.check()
        updates.installOnQuit()
        XCTAssertTrue(replacer.replaced.isEmpty, "quitting before the download finishes installs nothing")

        await updates.download()
        updates.restart()
        updates.installOnQuit()
        XCTAssertEqual(replacer.replaced.count, 1)
        XCTAssertEqual(replacer.replaced.first?.app, app)
        XCTAssertEqual(replacer.replaced.first?.relaunch, true)
    }

    func testQuittingInstallsWithoutReopening() async {
        let core = FakeUpdates()
        core.found = release
        let replacer = FakeReplacer()
        let updates = model(core, replacer)
        await updates.check()
        await updates.download()
        updates.installOnQuit()
        XCTAssertEqual(replacer.replaced.map { $0.relaunch }, [false])
    }

    func testACopyThatCannotReplaceItselfOnlyLinksToTheDownload() async {
        let translocated = URL(fileURLWithPath: "/private/var/folders/x/AppTranslocation/ABC/d/Aetheryte.app")
        XCTAssertEqual(model(FakeUpdates(), FakeReplacer(), app: translocated).mode, .moveToApplications)

        let core = FakeUpdates()
        core.found = release
        let updates = model(core, FakeReplacer(), writable: false)
        XCTAssertEqual(updates.mode, .manual)
        await updates.check()
        await updates.download()
        XCTAssertEqual(updates.stage, .available(release))
        XCTAssertTrue(core.downloads.isEmpty)
    }

    func testTheSwapScriptReplacesTheBundleAfterTheAppExits() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let app = root.appendingPathComponent("Applications/Aetheryte.app")
        let new = root.appendingPathComponent("cache/0.3.0/Aetheryte.app")
        for (bundle, version) in [(app, "old"), (new, "new")] {
            try FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
            try version.write(to: bundle.appendingPathComponent("version"), atomically: true, encoding: .utf8)
        }
        // A process that has already exited stands in for the quitting launcher.
        let gone = Process()
        gone.executableURL = URL(fileURLWithPath: "/usr/bin/true")
        try gone.run()
        gone.waitUntilExit()

        let swap = try XCTUnwrap(
            BundleReplacer.launchSwap(pid: gone.processIdentifier, app: app, new: new, relaunch: false))
        swap.waitUntilExit()
        XCTAssertEqual(swap.terminationStatus, 0)
        XCTAssertEqual(try String(contentsOf: app.appendingPathComponent("version"), encoding: .utf8), "new")
        XCTAssertFalse(FileManager.default.fileExists(atPath: new.path))
        let leftovers = try FileManager.default.contentsOfDirectory(atPath: app.deletingLastPathComponent().path)
        XCTAssertEqual(leftovers, ["Aetheryte.app"], "the old bundle is removed")
    }

    func testTheSwapScriptKeepsTheOldBundleWhenTheNewOneIsMissing() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let app = root.appendingPathComponent("Aetheryte.app")
        try FileManager.default.createDirectory(at: app, withIntermediateDirectories: true)
        try "old".write(to: app.appendingPathComponent("version"), atomically: true, encoding: .utf8)

        let swap = try XCTUnwrap(BundleReplacer.launchSwap(
            pid: 999_999, app: app, new: root.appendingPathComponent("missing.app"), relaunch: false))
        swap.waitUntilExit()
        XCTAssertEqual(try String(contentsOf: app.appendingPathComponent("version"), encoding: .utf8), "old")
    }
}
