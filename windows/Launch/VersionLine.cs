namespace Aetheryte.Windows;

/// <summary>The line above the launch button: progress, else the game version.</summary>
internal static class VersionLine
{
    public static string? For(
        LaunchPhase phase,
        bool gameSession,
        bool launchingGame,
        bool signingIn,
        bool pageReady,
        string? gameVersion,
        string? patchTarget)
    {
        // Hidden for the whole session, so the button does not move between running and syncing.
        if (gameSession) return null;
        if (phase == LaunchPhase.LoggingIn)
            return launchingGame ? "正在啟動遊戲…" : signingIn ? "登入伺服器…" : "安全驗證…";
        if (phase == LaunchPhase.Ready && !pageReady) return "正在載入安全驗證…";
        if (gameVersion is null) return null;
        var patching = phase == LaunchPhase.Patching;
        if (patching && patchTarget is not null) return $"遊戲 {gameVersion} → {patchTarget}";
        return !patching && patchTarget is null ? $"遊戲 {gameVersion} · 已是最新" : null;
    }
}
