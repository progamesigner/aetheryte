using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace Aetheryte.Windows;

/// <summary>The update pill beside the title bar buttons and its flyout.</summary>
public sealed partial class MainWindow
{
#if WINDOWS_APP_RUNTIME
    private const string UpdateFileKey = "windows-x64-slim";
#else
    private const string UpdateFileKey = "windows-x64";
#endif
    private const string UpdateGlyphArrow = "";
    private const string UpdateGlyphCheck = "";
    private const string UpdateGlyphSync = "\uE895";
    private const string UpdateGlyphWarning = "\uE7BA";

    private UpdateModel _updates;
    private DispatcherQueueTimer? _updateTimer;

    private UpdateModel CreateUpdates()
    {
        var updates = new UpdateModel(
            _core, new InnoSetupRunner(), _settings, UpdateFileKey, AppDataDir, LauncherVersion(), AppPaths.Current.Portable);
        updates.Changed += RenderUpdate;
        // An open flyout shows the full pill even after 稍後.
        UpdateFlyout.Opened += (_, _) => RenderUpdate();
        UpdateFlyout.Closed += (_, _) => RenderUpdate();
        return updates;
    }

    /// <summary>Checks now and every six hours, so a launcher left open still hears about a release.</summary>
    private void StartUpdateChecks()
    {
        _ = _updates.CheckAsync();
        _updateTimer = DispatcherQueue.CreateTimer();
        _updateTimer.Interval = TimeSpan.FromHours(6);
        _updateTimer.Tick += (_, _) => _ = _updates.CheckAsync();
        _updateTimer.Start();
    }

    /// <summary>A restart would cut off a patch, a login, a sync or the game.</summary>
    private bool UpdateRestartBlocked =>
        _controller.Phase is not (LaunchPhase.Idle or LaunchPhase.Ready or LaunchPhase.Failed or LaunchPhase.AwaitingInstall);

    private void RenderUpdate()
    {
        RenderAboutUpdate();
        var u = _updates;
        if (u.Stage == UpdateStage.None || u.Info is not { } info)
        {
            UpdateButton.Visibility = Visibility.Collapsed;
            return;
        }
        UpdateButton.Visibility = Visibility.Visible;
        var collapsed = u.Collapsed && u.Stage != UpdateStage.Downloading && !UpdateFlyout.IsOpen;
        UpdateButton.Style = (Style)RootGrid.Resources[
            collapsed ? "UpdatePillCollapsedStyle" : u.Stage == UpdateStage.Ready ? "UpdatePillReadyStyle" : "UpdatePillStyle"];
        var downloading = u.Stage == UpdateStage.Downloading;
        var percent = (int)Math.Round(u.Fraction * 100);
        UpdateText.Text = u.Stage switch
        {
            UpdateStage.Downloading => $"下載中 {percent}%",
            UpdateStage.Ready => "重新啟動以更新",
            _ => $"{info.Version} 可更新",
        };
        UpdateText.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        UpdateDot.Visibility = collapsed ? Visibility.Visible : Visibility.Collapsed;
        UpdateRing.Visibility = downloading ? Visibility.Visible : Visibility.Collapsed;
        UpdateRing.Value = percent;
        UpdateGlyph.Visibility = downloading ? Visibility.Collapsed : Visibility.Visible;
        UpdateGlyph.Glyph = u.Stage == UpdateStage.Ready ? UpdateGlyphCheck : UpdateGlyphArrow;
        var name = u.Stage == UpdateStage.Available ? $"有新版本 {info.Version}" : UpdateText.Text;
        AutomationProperties.SetName(UpdateButton, name);
        ToolTipService.SetToolTip(UpdateButton, name);

        UpdateBadgeGlyph.Glyph = UpdateGlyph.Glyph;
        UpdateTitle.Text = u.Stage == UpdateStage.Ready ? $"Aetheryte {info.Version} 已下載" : $"Aetheryte {info.Version} 已推出";
        UpdateSubtitle.Text = u.Stage == UpdateStage.Ready ? "重新啟動後套用"
            : u.Portable || info.Size <= 0 ? $"目前 {u.CurrentVersion}"
            : $"目前 {u.CurrentVersion} · 約 {FormatMegabytes(info.Size)}";

        UpdateNotesPanel.Visibility = u.Stage == UpdateStage.Available ? Visibility.Visible : Visibility.Collapsed;
        UpdateNotesList.Children.Clear();
        foreach (var line in info.Highlights)
        {
            UpdateNotesList.Children.Add(new TextBlock { Text = "• " + line, TextWrapping = TextWrapping.Wrap });
        }
        UpdateNotesScroll.ChangeView(null, 0, null, disableAnimation: true);

        UpdateProgressPanel.Visibility = downloading ? Visibility.Visible : Visibility.Collapsed;
        UpdateProgressBar.Value = percent;
        UpdateProgressText.Text =
            $"已下載 {FormatMegabytes(u.Downloaded)} / {FormatMegabytes(info.Size)}，可以照常登入、玩遊戲。";

        var note = UpdateNoteText(u);
        UpdateNote.Message = note ?? "";
        UpdateNote.Visibility = note is null ? Visibility.Collapsed : Visibility.Visible;

        UpdateLaterButton.Visibility = downloading ? Visibility.Collapsed : Visibility.Visible;
        UpdateActionButton.Content = u.Stage switch
        {
            UpdateStage.Downloading => "在背景下載",
            UpdateStage.Ready => "立即重新啟動",
            _ => u.Portable ? "前往下載" : "下載並更新",
        };
        UpdateActionButton.IsEnabled = u.Stage != UpdateStage.Ready || !UpdateRestartBlocked;
    }

    private string? UpdateNoteText(UpdateModel u) => u.Stage switch
    {
        UpdateStage.Available when u.Failure is { } failure => failure,
        UpdateStage.Available when u.Portable => "免安裝版需要到下載頁面取得新的壓縮檔，解壓縮後覆蓋舊的資料夾，data 資料夾會保留。",
        UpdateStage.Ready when _controller.Phase == LaunchPhase.GameRunning =>
            "遊戲執行中不會打擾你，結束遊戲、關閉 Aetheryte 後會自動安裝。",
        UpdateStage.Ready when UpdateRestartBlocked => "目前的工作完成後才能重新啟動。",
        UpdateStage.Ready => "不急著重新啟動也沒關係，下次關閉 Aetheryte 時會自動安裝。",
        _ => null,
    };

    private static string FormatMegabytes(long bytes) => $"{bytes / 1_000_000.0:0.0} MB";

    private async void UpdateAction_Click(object sender, RoutedEventArgs e)
    {
        switch (_updates.Stage)
        {
            case UpdateStage.Available when _updates.Portable:
                OpenWeb(_updates.Info?.NotesUrl);
                UpdateFlyout.Hide();
                break;
            case UpdateStage.Available:
                await _updates.DownloadAsync();
                break;
            case UpdateStage.Downloading:
                UpdateFlyout.Hide();
                break;
            case UpdateStage.Ready when !UpdateRestartBlocked:
                _updates.Restart();
                _quitting = true;
                _tray?.Dispose();
                _tray = null;
                Application.Current.Exit();
                break;
        }
    }

    private void UpdateLater_Click(object sender, RoutedEventArgs e)
    {
        UpdateFlyout.Hide();
        _updates.Later();
    }

    private void UpdateNotes_Click(object sender, RoutedEventArgs e) => OpenWeb(_updates.Info?.NotesUrl);

    /// <summary>About's update card; also run when About opens, so 今天 and 昨天 stay true.</summary>
    private void RenderAboutUpdate()
    {
        var status = UpdateStatus.Describe(_updates, DateTimeOffset.Now, TimeZoneInfo.Local);
        AboutUpdateLine.Text = status.Line;
        AboutUpdateDetail.Text = status.Detail ?? "";
        AboutUpdateDetail.Visibility = status.Detail is null ? Visibility.Collapsed : Visibility.Visible;
        AboutUpdateAction.Text = status.Action;
        AboutUpdateButton.IsEnabled = status.ActionEnabled;
        AboutUpdateButton.Style = status.OpensUpdate ? (Style)Application.Current.Resources["AccentButtonStyle"] : null;
        AboutUpdateRing.IsActive = _updates.Checking;
        AboutUpdateRing.Visibility = _updates.Checking ? Visibility.Visible : Visibility.Collapsed;
        AboutUpdateIcon.Glyph = _updates.Checking ? UpdateGlyphSync
            : status.OpensUpdate ? UpdateGlyphArrow
            : _updates.CheckFailure is not null ? UpdateGlyphWarning
            : UpdateGlyphCheck;
    }

    private void AboutUpdate_Click(object sender, RoutedEventArgs e)
    {
        if (UpdateStatus.Describe(_updates, DateTimeOffset.Now, TimeZoneInfo.Local).OpensUpdate)
        {
            // Settings hide the title bar's actions; the flyout opens once they are back in the layout.
            _controller.SettingsOpen = false;
            DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, () => UpdateFlyout.ShowAt(UpdateButton));
            return;
        }
        _ = _updates.CheckAsync();
    }

    private void UpdateNotesList_SizeChanged(object sender, SizeChangedEventArgs e) => RenderNotesFade();

    private void UpdateNotesScroll_ViewChanged(object? sender, ScrollViewerViewChangedEventArgs e) => RenderNotesFade();

    /// <summary>The fade says more notes wait below; it goes once the last line is in view.</summary>
    private void RenderNotesFade() =>
        UpdateNotesFade.Visibility = UpdateNotesScroll.VerticalOffset < UpdateNotesScroll.ScrollableHeight - 1
            ? Visibility.Visible
            : Visibility.Collapsed;
}
