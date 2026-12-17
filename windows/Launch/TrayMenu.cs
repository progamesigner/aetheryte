namespace Aetheryte.Windows;

/// <summary>The notification-area menu: a status line during a game session, then show or hide, then quit.</summary>
internal sealed record TrayMenu(string? Status, string ToggleLabel)
{
    public const string QuitLabel = "結束 Aetheryte";

    public static TrayMenu For(string? status, bool windowShown) =>
        new(status, windowShown ? "隱藏 Aetheryte" : "顯示 Aetheryte");
}
