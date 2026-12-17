namespace Aetheryte.Windows;

/// <summary>
/// One dialog at a time: WinUI throws when a second ContentDialog opens, so a request made while
/// one is showing is dropped rather than queued.
/// </summary>
internal sealed class DialogGate
{
    public bool IsOpen { get; private set; }

    /// <summary>The dialog's result, or null when another one is still open.</summary>
    public async Task<T?> ShowAsync<T>(Func<Task<T>> show) where T : struct
    {
        if (IsOpen) return null;
        IsOpen = true;
        try
        {
            return await show();
        }
        finally
        {
            IsOpen = false;
        }
    }
}
