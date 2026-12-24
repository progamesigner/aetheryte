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
            return Words.T(launchingGame ? "login.starting" : signingIn ? "login.connecting" : "login.verifying");
        if (phase == LaunchPhase.Ready && !pageReady) return Words.T("login.verify_loading");
        if (gameVersion is null) return null;
        var patching = phase == LaunchPhase.Patching;
        if (patching && patchTarget is not null) return Words.T("patch.version_change", ("from", gameVersion), ("to", patchTarget));
        return !patching && patchTarget is null ? Words.T("patch.version_latest", ("version", gameVersion)) : null;
    }
}
