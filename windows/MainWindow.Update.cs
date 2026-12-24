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
            UpdateStage.Downloading => Words.T("update.downloading", ("percent", $"{percent}")),
            UpdateStage.Ready => Words.T("update.restart"),
            _ => Words.T("update.pill", ("version", info.Version)),
        };
        UpdateText.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        UpdateDot.Visibility = collapsed ? Visibility.Visible : Visibility.Collapsed;
        UpdateRing.Visibility = downloading ? Visibility.Visible : Visibility.Collapsed;
        UpdateRing.Value = percent;
        UpdateGlyph.Visibility = downloading ? Visibility.Collapsed : Visibility.Visible;
        UpdateGlyph.Glyph = u.Stage == UpdateStage.Ready ? UpdateGlyphCheck : UpdateGlyphArrow;
        var name = u.Stage == UpdateStage.Available ? Words.T("update.released", ("version", info.Version)) : UpdateText.Text;
        AutomationProperties.SetName(UpdateButton, name);
        ToolTipService.SetToolTip(UpdateButton, name);

        UpdateBadgeGlyph.Glyph = UpdateGlyph.Glyph;
        UpdateTitle.Text = Words.T(
            u.Stage == UpdateStage.Ready ? "update.ready" : "update.released", ("version", info.Version));
        UpdateSubtitle.Text = u.Stage == UpdateStage.Ready ? Words.T("update.ready_about")
            : u.Portable || info.Size <= 0 ? Words.T("update.current", ("version", u.CurrentVersion))
            : Words.T("update.current_size", ("version", u.CurrentVersion), ("size", FormatMegabytes(info.Size)));

        UpdateNotesPanel.Visibility = u.Stage == UpdateStage.Available ? Visibility.Visible : Visibility.Collapsed;
        UpdateNotesList.Children.Clear();
        foreach (var line in info.Highlights(Words.Language))
        {
            UpdateNotesList.Children.Add(new TextBlock { Text = "• " + line, TextWrapping = TextWrapping.Wrap });
        }
        UpdateNotesScroll.ChangeView(null, 0, null, disableAnimation: true);

        UpdateProgressPanel.Visibility = downloading ? Visibility.Visible : Visibility.Collapsed;
        UpdateProgressBar.Value = percent;
        UpdateProgressText.Text = Words.T(
            "update.progress", ("done", FormatMegabytes(u.Downloaded)), ("total", FormatMegabytes(info.Size)));

        var note = UpdateNoteText(u);
        UpdateNote.Message = note ?? "";
        UpdateNote.Visibility = note is null ? Visibility.Collapsed : Visibility.Visible;

        UpdateLaterButton.Visibility = downloading ? Visibility.Collapsed : Visibility.Visible;
        UpdateActionButton.Content = u.Stage switch
        {
            UpdateStage.Downloading => Words.T("update.background"),
            UpdateStage.Ready => Words.T("update.restart_now"),
            _ => Words.T(u.Portable ? "update.goto" : "update.install"),
        };
        UpdateActionButton.IsEnabled = u.Stage != UpdateStage.Ready || !UpdateRestartBlocked;
    }

    private string? UpdateNoteText(UpdateModel u) => u.Stage switch
    {
        UpdateStage.Available when u.Failure is { } failure => failure.Shown,
        UpdateStage.Available when u.Portable => Words.T("update.portable"),
        UpdateStage.Ready when _controller.Phase == LaunchPhase.GameRunning => Words.T("update.after_game"),
        UpdateStage.Ready when UpdateRestartBlocked => Words.T("update.after_task"),
        UpdateStage.Ready => Words.T("update.restart_later"),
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
