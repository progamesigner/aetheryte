using System.Text.Json;

namespace Aetheryte.Windows;

internal enum LaunchPhase
{
    /// <summary>Before <see cref="LaunchController.Start"/>.</summary>
    Idle,
    CheckingUpdate,
    /// <summary>The folder is empty or holds an unfinished install; installing waits for the user.</summary>
    AwaitingInstall,
    Patching,
    Syncing,
    Ready,
    /// <summary>From the page's reCAPTCHA until the game starts or login fails.</summary>
    LoggingIn,
    GameRunning,
    /// <summary>A conflict found after the game ends finishes the session once it is resolved.</summary>
    Conflict,
    Failed,
}

internal sealed record InstallOffer(bool Resume, long DownloadBytes, long InstalledBytes);

/// <summary>One differing file; a null hash means the file is missing on that side.</summary>
internal sealed record ConflictFile(string Path, string? Base, string? Local, string? Remote, Message Change)
{
    public bool LocalChanged => Local != Base;
    public bool RemoteChanged => Remote != Base;
}

internal enum SyncSide { Local, Remote }

internal sealed record SyncSpec(string UserPath, string Store, string Profile, string StateFile, string Machine);

/// <summary>Email and password arrive hex-encoded from the page.</summary>
internal sealed record LoginRequest(string Email, string Password, string Otp, string RecaptchaToken);

internal sealed record PatchProgress(
    string Stage, int Index, int Count, string Name, long Downloaded, long Total, long BytesPerSecond, long? EtaSeconds)
{
    public static PatchProgress? Parse(string json)
    {
        try
        {
            using var doc = JsonDocument.Parse(json);
            var root = doc.RootElement;
            return new PatchProgress(
                Json.String(root, "stage") ?? "",
                (int)Json.Long(root, "index"),
                (int)Json.Long(root, "count"),
                Json.String(root, "name") ?? "",
                Json.Long(root, "downloaded"),
                Json.Long(root, "total"),
                Json.Long(root, "bytes_per_second"),
                root.TryGetProperty("eta_seconds", out var eta) && eta.TryGetInt64(out var seconds) ? seconds : null);
        }
        catch (JsonException)
        {
            return null;
        }
    }
}
