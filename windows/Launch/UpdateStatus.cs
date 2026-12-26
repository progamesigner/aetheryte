using System.Globalization;

namespace Aetheryte.Windows;

/// <summary>What About's update card says, and what its button does.</summary>
internal sealed record UpdateStatusText(string Line, string? Detail, string Action, bool ActionEnabled, bool OpensUpdate);

internal static class UpdateStatus
{
    public static (string Style, bool Collapsed) Pill(UpdateStage stage, bool later, bool open)
    {
        if (later && !open && stage != UpdateStage.Downloading) return ("UpdatePillCollapsedStyle", true);
        return (stage == UpdateStage.Ready ? "UpdatePillReadyStyle" : "UpdatePillStyle", false);
    }

    public static UpdateStatusText Describe(UpdateModel u, DateTimeOffset now, TimeZoneInfo zone)
    {
        string When(DateTimeOffset at) => TimeLabel(at, now, zone);
        if (u.Checking) return new(Words.T("update.checking_now"), null, Words.T("update.checking"), false, false);
        if (u.CheckFailure == "not_configured")
        {
            return new(Words.T("update.no_key"), null, Words.T("update.check"), false, false);
        }
        if (u.Stage != UpdateStage.None && u.Info is { } info)
        {
            var line = u.LastChecked is { } at
                ? Words.T("update.found", ("version", info.Version), ("time", When(at)))
                : Words.T("update.released", ("version", info.Version));
            return new(line, null, Words.T("update.view"), true, true);
        }
        if (u.CheckFailure is { } kind && u.LastAttempt is { } attempt)
        {
            var detail = u.LastChecked is { } good ? Words.T("update.last_success", ("time", When(good))) : null;
            var line = Words.T("update.last_tried", ("message", Words.T(Reason(kind))), ("time", When(attempt)));
            return new(line, detail, Words.T("update.check"), true, false);
        }
        var checkedLine = u.LastChecked is { } last ? Words.T("update.latest", ("time", When(last))) : Words.T("update.never");
        return new(checkedLine, null, Words.T("update.check"), true, false);
    }

    private static string Reason(string kind) => kind switch
    {
        "network" => "update.offline",
        "signature" => "update.bad_signature",
        "format" => "update.unreadable",
        _ => "update.check_failed",
    };

    /// <summary>今天 14:32, 昨天 09:10, else the full date, all in the given zone.</summary>
    public static string TimeLabel(DateTimeOffset at, DateTimeOffset now, TimeZoneInfo zone)
    {
        var local = TimeZoneInfo.ConvertTime(at, zone);
        var today = TimeZoneInfo.ConvertTime(now, zone).Date;
        var time = local.ToString("HH:mm", CultureInfo.InvariantCulture);
        if (local.Date == today) return Words.T("update.today", ("time", time));
        if (local.Date == today.AddDays(-1)) return Words.T("update.yesterday", ("time", time));
        return local.ToString("yyyy/MM/dd HH:mm", CultureInfo.InvariantCulture);
    }
}
