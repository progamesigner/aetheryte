import Foundation

/// What About's update section says, and what its button does.
public struct UpdateStatus: Equatable, Sendable {
    public let line: String
    public let detail: String?
    public let action: String
    public let actionEnabled: Bool
    public let opensUpdate: Bool

    @MainActor
    public static func describe(_ u: UpdateModel, now: Date, calendar: Calendar = .current) -> UpdateStatus {
        func when(_ at: Date) -> String { timeLabel(at, now: now, calendar: calendar) }
        if u.checking {
            return UpdateStatus(line: "正在檢查更新…", detail: nil, action: "檢查中", actionEnabled: false, opensUpdate: false)
        }
        if u.checkFailure == "not_configured" {
            return UpdateStatus(
                line: "這個版本沒有內建更新金鑰，不會檢查更新", detail: nil, action: "檢查更新",
                actionEnabled: false, opensUpdate: false)
        }
        if let info = u.stage.info {
            let line = u.lastChecked.map { "有新版本 \(info.version) · 上次檢查：\(when($0))" } ?? "有新版本 \(info.version)"
            return UpdateStatus(line: line, detail: nil, action: "查看更新", actionEnabled: true, opensUpdate: true)
        }
        if let kind = u.checkFailure, let attempt = u.lastAttempt {
            return UpdateStatus(
                line: "\(reason(kind)) · 上次嘗試：\(when(attempt))",
                detail: u.lastChecked.map { "上次成功檢查：\(when($0))" }, action: "檢查更新",
                actionEnabled: true, opensUpdate: false)
        }
        let line = u.lastChecked.map { "已是最新版本 · 上次檢查：\(when($0))" } ?? "尚未檢查更新"
        return UpdateStatus(line: line, detail: nil, action: "檢查更新", actionEnabled: true, opensUpdate: false)
    }

    private static func reason(_ kind: String) -> String {
        switch kind {
        case "network": "無法連線到更新伺服器"
        case "signature": "更新資訊的簽章驗證失敗"
        case "format": "無法辨識更新資訊"
        default: "檢查更新時發生錯誤"
        }
    }

    /// 今天 14:32, 昨天 09:10, else the full date, all in the calendar's time zone.
    public static func timeLabel(_ at: Date, now: Date, calendar: Calendar) -> String {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.calendar = Calendar(identifier: .gregorian)
        format.timeZone = calendar.timeZone
        format.dateFormat = "HH:mm"
        let time = format.string(from: at)
        if calendar.isDate(at, inSameDayAs: now) { return "今天 \(time)" }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now), calendar.isDate(at, inSameDayAs: yesterday) {
            return "昨天 \(time)"
        }
        format.dateFormat = "yyyy/MM/dd HH:mm"
        return format.string(from: at)
    }
}

extension UpdateModel.Stage {
    /// The release this stage is about; nil before one is found.
    public var info: UpdateInfo? {
        switch self {
        case .none: nil
        case .available(let info), .downloading(let info, _), .ready(let info, _): info
        }
    }
}
