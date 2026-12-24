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
            return UpdateStatus(line: t("update.checking_now"), detail: nil, action: t("update.checking"), actionEnabled: false, opensUpdate: false)
        }
        if u.checkFailure == "not_configured" {
            return UpdateStatus(
                line: t("update.no_key"), detail: nil, action: t("update.check"),
                actionEnabled: false, opensUpdate: false)
        }
        if let info = u.stage.info {
            let line = u.lastChecked.map { t("update.found", ["version": info.version, "time": when($0)]) }
                ?? t("update.released", ["version": info.version])
            return UpdateStatus(line: line, detail: nil, action: t("update.view"), actionEnabled: true, opensUpdate: true)
        }
        if let kind = u.checkFailure, let attempt = u.lastAttempt {
            return UpdateStatus(
                line: t("update.last_tried", ["message": reason(kind), "time": when(attempt)]),
                detail: u.lastChecked.map { t("update.last_success", ["time": when($0)]) }, action: t("update.check"),
                actionEnabled: true, opensUpdate: false)
        }
        let line = u.lastChecked.map { t("update.latest", ["time": when($0)]) } ?? t("update.never")
        return UpdateStatus(line: line, detail: nil, action: t("update.check"), actionEnabled: true, opensUpdate: false)
    }

    @MainActor
    private static func reason(_ kind: String) -> String {
        switch kind {
        case "network": t("update.offline")
        case "signature": t("update.bad_signature")
        case "format": t("update.unreadable")
        default: t("update.check_failed")
        }
    }

    /// 今天 14:32, 昨天 09:10, else the full date, all in the calendar's time zone.
    @MainActor
    public static func timeLabel(_ at: Date, now: Date, calendar: Calendar) -> String {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.calendar = Calendar(identifier: .gregorian)
        format.timeZone = calendar.timeZone
        format.dateFormat = "HH:mm"
        let time = format.string(from: at)
        if calendar.isDate(at, inSameDayAs: now) { return t("update.today", ["time": time]) }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now), calendar.isDate(at, inSameDayAs: yesterday) {
            return t("update.yesterday", ["time": time])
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
