namespace Aetheryte.Windows;

/// <summary>The notification-area menu: a status line during a game session, then show or hide, then quit.</summary>
internal sealed record TrayMenu(string? Status, string ToggleLabel)
{
    public static string QuitLabel => Words.T("app.quit");

    public static TrayMenu For(string? status, bool windowShown) =>
        new(status, Words.T(windowShown ? "app.hide" : "app.show"));
}
