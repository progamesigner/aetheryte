import Foundation

public struct UpdateFile: Codable, Equatable, Sendable {
    public let urls: [String]
    public let size: UInt64
    public let sha256: String

    public init(urls: [String], size: UInt64, sha256: String) {
        self.urls = urls
        self.size = size
        self.sha256 = sha256
    }
}

/// A newer launcher, as the core's signed update manifest describes it.
public struct UpdateInfo: Decodable, Equatable, Sendable {
    public let version: String
    public let notesUrl: String
    public let notes: [String: [String]]
    /// This build's file; nil when the release has none for it.
    public let file: UpdateFile?

    public init(version: String, notesUrl: String, notes: [String: [String]], file: UpdateFile?) {
        self.version = version
        self.notesUrl = notesUrl
        self.notes = notes
        self.file = file
    }

    /// The launcher's own language first.
    public var highlights: [String] {
        notes["zh-TW"] ?? notes.keys.sorted().first.flatMap { notes[$0] } ?? []
    }
}

public struct UpdateProgress: Decodable, Equatable, Sendable {
    public let downloaded: UInt64
    public let total: UInt64

    public init(downloaded: UInt64, total: UInt64) {
        self.downloaded = downloaded
        self.total = total
    }

    public var fraction: Double { total == 0 ? 0 : min(1, Double(downloaded) / Double(total)) }
}

/// The core's update calls; both block on the network.
public protocol UpdateAPI: Sendable {
    /// nil when this is the newest launcher, or when the check failed.
    func updateCheck(file: String) -> UpdateInfo?
    func updateDownload(
        _ file: UpdateFile, to dest: URL, progress: @escaping @Sendable (UpdateProgress) -> Void
    ) -> CallResult
}

/// Unpacks a downloaded update and swaps it for the running app.
public protocol AppReplacer: Sendable {
    /// The checked new app bundle, or why it was refused.
    func prepare(zip: URL, version: String, into dir: URL) -> Result<URL, UpdateRefusal>
    /// Swaps the bundle once this process exits; returns at once.
    func replace(_ app: URL, with new: URL, relaunch: Bool)
}

public struct UpdateRefusal: Error, Equatable, Sendable {
    public let reason: String
    public init(_ reason: String) { self.reason = reason }
}

/// The title bar's update pill and its popover; checks, downloads and installs on quit.
@MainActor
public final class UpdateModel: ObservableObject {
    public enum Stage: Equatable, Sendable {
        case none
        case available(UpdateInfo)
        case downloading(UpdateInfo, UpdateProgress)
        /// Downloaded and checked: installs on restart or quit.
        case ready(UpdateInfo, newApp: URL)
    }

    /// Whether this copy can replace itself.
    public enum Mode: Equatable, Sendable {
        case install
        /// macOS runs an app opened from Downloads or a disk image from a read-only copy.
        case moveToApplications
        /// The folder is not writable for this user: the release page has the download.
        case manual
    }

    @Published public private(set) var stage: Stage = .none
    /// "稍後" folds the pill to an icon until the next launch.
    @Published public var collapsed = false
    @Published public private(set) var failure: String?
    public let mode: Mode
    public let currentVersion: String

    private let core: UpdateAPI
    private let replacer: AppReplacer
    private let app: URL
    private let cache: URL
    private let fileKey: String
    private var handedOff = false

    public init(
        core: UpdateAPI, replacer: AppReplacer, app: URL, cache: URL, currentVersion: String,
        fileKey: String = "macos-arm64",
        writable: (String) -> Bool = { FileManager.default.isWritableFile(atPath: $0) }
    ) {
        self.core = core
        self.replacer = replacer
        self.app = app
        self.cache = cache
        self.currentVersion = currentVersion
        self.fileKey = fileKey
        mode = Self.mode(for: app, writable: writable)
    }

    public static func mode(for app: URL, writable: (String) -> Bool) -> Mode {
        if app.path.contains("/AppTranslocation/") { return .moveToApplications }
        let folder = app.deletingLastPathComponent().path
        return writable(folder) && writable(app.path) ? .install : .manual
    }

    /// Asks the core once; a failure stays silent and the next launch tries again.
    public func check() async {
        guard case .none = stage else { return }
        let core = core
        let key = fileKey
        let found = await Self.background { core.updateCheck(file: key) }
        guard case .none = stage, let found else { return }
        stage = .available(found)
    }

    /// Downloads, unpacks and checks the update; any failure returns to `.available`.
    public func download() async {
        guard case .available(let info) = stage, mode == .install else { return }
        guard let file = info.file else {
            failure = "這個版本沒有 macOS 的更新檔。"
            return
        }
        failure = nil
        collapsed = false
        stage = .downloading(info, UpdateProgress(downloaded: 0, total: file.size))
        let folder = cache.appendingPathComponent("updates")
        let zip = folder.appendingPathComponent("aetheryte-\(info.version)-\(fileKey).zip")
        let core = core
        let reply = await Self.background {
            try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            return core.updateDownload(file, to: zip) { progress in
                Task { @MainActor [weak self] in self?.advance(info, progress) }
            }
        }
        guard reply.ok else {
            fail(info, "下載失敗，請稍後再試。")
            return
        }
        let replacer = replacer
        let unpacked = folder.appendingPathComponent(info.version)
        let prepared = await Self.background {
            replacer.prepare(zip: zip, version: info.version, into: unpacked)
        }
        switch prepared {
        case .success(let newApp): stage = .ready(info, newApp: newApp)
        case .failure(let refusal): fail(info, refusal.reason)
        }
    }

    private func advance(_ info: UpdateInfo, _ progress: UpdateProgress) {
        guard case .downloading(let current, _) = stage, current == info else { return }
        stage = .downloading(info, progress)
    }

    private func fail(_ info: UpdateInfo, _ message: String) {
        stage = .available(info)
        failure = message
    }

    public func later() { collapsed = true }

    /// Hands the swap to a helper that waits for this process; the app quits right after.
    public func restart() {
        handOff(relaunch: true)
    }

    /// A downloaded update installs when the launcher quits, without reopening it.
    public func installOnQuit() {
        handOff(relaunch: false)
    }

    private func handOff(relaunch: Bool) {
        guard !handedOff, case .ready(_, let newApp) = stage else { return }
        handedOff = true
        replacer.replace(app, with: newApp, relaunch: relaunch)
    }

    private static func background<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async { continuation.resume(returning: work()) }
        }
    }
}

/// The production replacer: ditto, codesign and a shell helper that waits for the app to exit.
public struct BundleReplacer: AppReplacer {
    public let bundleID: String

    public init(bundleID: String) { self.bundleID = bundleID }

    public func prepare(zip: URL, version: String, into dir: URL) -> Result<URL, UpdateRefusal> {
        let files = FileManager.default
        try? files.removeItem(at: dir)
        guard Self.run("/usr/bin/ditto", ["-x", "-k", zip.path, dir.path]) == 0 else {
            return .failure(UpdateRefusal("無法解壓縮更新檔。"))
        }
        let new = dir.appendingPathComponent("Aetheryte.app")
        guard let info = Bundle(url: new)?.infoDictionary,
              info["CFBundleIdentifier"] as? String == bundleID,
              info["CFBundleShortVersionString"] as? String == version
        else { return .failure(UpdateRefusal("更新檔裡的 app 不是這個版本的 Aetheryte。")) }
        guard Self.run("/usr/bin/codesign", ["--verify", "--deep", "--strict", new.path]) == 0 else {
            return .failure(UpdateRefusal("更新檔的程式碼簽章驗證失敗。"))
        }
        return .success(new)
    }

    public func replace(_ app: URL, with new: URL, relaunch: Bool) {
        Self.launchSwap(
            pid: ProcessInfo.processInfo.processIdentifier, app: app, new: new, relaunch: relaunch)
    }

    /// Waits for `pid`, moves the old bundle aside, puts the new one in place and, on success,
    /// removes the old one; a failed move puts the old bundle back.
    static let swapScript = """
        pid=$1 app=$2 new=$3 relaunch=$4
        while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
        old="$app.replaced-$$"
        mv "$app" "$old" || exit 1
        if mv "$new" "$app"; then rm -rf "$old"; else mv "$old" "$app"; fi
        if [ "$relaunch" = 1 ]; then open "$app"; fi
        """

    @discardableResult
    static func launchSwap(pid: Int32, app: URL, new: URL, relaunch: Bool) -> Process? {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.arguments = ["-c", swapScript, "aetheryte-update", String(pid), app.path, new.path,
                             relaunch ? "1" : "0"]
        do {
            try process.run()
            return process
        } catch {
            return nil
        }
    }

    private static func run(_ tool: String, _ arguments: [String]) -> Int32 {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
            process.waitUntilExit()
            return process.terminationStatus
        } catch {
            return -1
        }
    }
}
