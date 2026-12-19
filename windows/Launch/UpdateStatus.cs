using System.Globalization;

namespace Aetheryte.Windows;

/// <summary>What About's update card says, and what its button does.</summary>
internal sealed record UpdateStatusText(string Line, string? Detail, string Action, bool ActionEnabled, bool OpensUpdate);

internal static class UpdateStatus
{
    public static UpdateStatusText Describe(UpdateModel u, DateTimeOffset now, TimeZoneInfo zone)
    {
        string When(DateTimeOffset at) => TimeLabel(at, now, zone);
        if (u.Checking) return new("正在檢查更新…", null, "檢查中", false, false);
        if (u.CheckFailure == "not_configured")
        {
            return new("這個版本沒有內建更新金鑰，不會檢查更新", null, "檢查更新", false, false);
        }
        if (u.Stage != UpdateStage.None && u.Info is { } info)
        {
            var line = u.LastChecked is { } at ? $"有新版本 {info.Version} · 上次檢查：{When(at)}" : $"有新版本 {info.Version}";
            return new(line, null, "查看更新", true, true);
        }
        if (u.CheckFailure is { } kind && u.LastAttempt is { } attempt)
        {
            var detail = u.LastChecked is { } good ? $"上次成功檢查：{When(good)}" : null;
            return new($"{Reason(kind)} · 上次嘗試：{When(attempt)}", detail, "檢查更新", true, false);
        }
        if (u.LastChecked is { } last) return new($"已是最新版本 · 上次檢查：{When(last)}", null, "檢查更新", true, false);
        return new("尚未檢查更新", null, "檢查更新", true, false);
    }

    private static string Reason(string kind) => kind switch
    {
        "network" => "無法連線到更新伺服器",
        "signature" => "更新資訊的簽章驗證失敗",
        "format" => "無法辨識更新資訊",
        _ => "檢查更新時發生錯誤",
    };

    /// <summary>今天 14:32, 昨天 09:10, else the full date, all in the given zone.</summary>
    public static string TimeLabel(DateTimeOffset at, DateTimeOffset now, TimeZoneInfo zone)
    {
        var local = TimeZoneInfo.ConvertTime(at, zone);
        var today = TimeZoneInfo.ConvertTime(now, zone).Date;
        var time = local.ToString("HH:mm", CultureInfo.InvariantCulture);
        if (local.Date == today) return $"今天 {time}";
        if (local.Date == today.AddDays(-1)) return $"昨天 {time}";
        return local.ToString("yyyy/MM/dd HH:mm", CultureInfo.InvariantCulture);
    }
}
