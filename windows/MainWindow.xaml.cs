using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text.Json;
using Microsoft.UI;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Microsoft.Web.WebView2.Core;
using Windows.Foundation;
using Windows.Graphics;
using Windows.Storage.Pickers;
using Windows.UI.ViewManagement;
using WinRT.Interop;

namespace Aetheryte.Windows;

/// <summary>Renders <see cref="LaunchController"/> and forwards user actions; the flow lives there.</summary>
public sealed partial class MainWindow : Window
{
    /// <summary>What the main button does; its label comes from the phase (see the Flow artboard).</summary>
    private enum MainAction { None, Install, Launch, Hide, Apply, Retry }

    private static readonly string AppDataDir = AppPaths.Current.Data;

    private string[] _launchArgs;
    private readonly CoreBridge _core = new();
    private readonly JsonFileSettingsStore _settings = new(Path.Combine(AppDataDir, "config.json"));
    /// <summary>Taiwan's settings; the only region so far.</summary>
    private readonly RegionSettings _region;
    private readonly AccountList _accounts;
    private readonly SavedSecrets _secrets;
    private readonly LaunchController _controller;
    private readonly Dictionary<string, SyncSide> _choices = [];
    private readonly UISettings _uiSettings = new();
    private readonly AccessibilitySettings _accessibility = new();
    private string? _pageBackgroundScript;
    private int _pageBackgroundVersion;
    private IReadOnlyList<ConflictFile>? _renderedConflicts;
    private LaunchPhase _renderedPhase = LaunchPhase.Idle;
    private bool? _pageLocked;
    private bool _initialized;
    private MainAction _action;
    private readonly PageGate _page;
    /// <summary>The page reported submit_login; the status line moves on from 安全驗證.</summary>
    private bool _signingIn;
    private string _email = "";
    private DispatcherQueueTimer? _playTimer;
    private DateTime _gameStarted;
    private TrayIcon? _tray;
    private bool _quitting;
    /// <summary>Ours, because the native build cannot cast AppWindow.Presenter back to this type.</summary>
    private readonly OverlappedPresenter _presenter = OverlappedPresenter.Create();
    private readonly DialogGate _dialogs = new();

    /// <summary>The app icon copied next to the exe; the exe also embeds it.</summary>
    internal static readonly string AppIconPath = Path.Combine(AppContext.BaseDirectory, "Assets", "aetheryte.ico");

    public MainWindow(string[] launchArgs)
    {
        _launchArgs = launchArgs;
        // Before the first element that names a text.
        Words.Start(_settings, CoreBridge.TextsJson, CultureInfo.CurrentUICulture.Name);
        InitializeComponent();
        RootGrid.Language = Words.Language;
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        AppWindow.SetIcon(AppIconPath);
        AboutIcon.Source = new BitmapImage(new Uri(AppIconPath))
        {
            DecodePixelType = DecodePixelType.Logical,
            DecodePixelWidth = 32,
        };
        // Caption buttons as tall as the 48 DIP title bar, so they line up with ours.
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Tall;
        AppTitleBar.SizeChanged += (_, _) => AlignTitleBarActions();
        TitleBarActions.SizeChanged += (_, _) => AlignTitleBarActions();
        foreach (var part in new FrameworkElement[] { TitleBarActions, BannerArea, NewsSide, LoginCard })
        {
            part.SizeChanged += (_, _) => QueueSpots();
        }
        // XamlRoot exists only once loaded; RightInset is in physical pixels, so DPI changes move it.
        RootGrid.Loaded += (_, _) => RootGrid.XamlRoot.Changed += (_, _) => AlignTitleBarActions();
        SizeWindow();
        FillLanguages();
        RenderVersion();
        Words.Changed += Speak;

        RegionSettings.MoveLegacy(_settings);
        _region = new RegionSettings(_settings, RegionSettings.Taiwan);
        _accounts = new AccountList(_settings, _region, RegionSettings.Taiwan);
        _secrets = new SavedSecrets(_accounts, _settings, SecretAsync, new HelloKey());
        var layout = RegionLayout.For("taiwan", AppPaths.Current, CoreBridge.RegionLayoutJson);
        _controller = new LaunchController(
            _core,
            _region,
            new ProcessGameLauncher(),
            layout.SyncState,
            layout.Profiles,
            layout.DefaultUserDir,
            Environment.MachineName);
        _page = new PageGate(_controller);
        _updates = CreateUpdates();
        RenderAccounts();
        _controller.Changed += Render;
        // The page ends its submitting state on login_result and keeps what the user typed.
        _controller.LoginTimedOut += () => SendLoginResult(false, LaunchController.LoginTimeoutMessage);
        // The page's fields stay disabled while it signs in, so this email logged in.
        _controller.LoggedIn += () =>
        {
            _accounts.Remember(_email);
            RenderAccounts();
        };
        _controller.Attention += message =>
        {
            ShowWindow();
            _tray?.Notify(message.Shown);
        };
        _controller.Finished += () =>
        {
            _quitting = true;
            _updates.InstallOnQuit();
            _tray?.Dispose();
            _tray = null;
            Application.Current.Exit();
        };

        RootGrid.ActualThemeChanged += (_, _) => ApplyThemeChrome();
        // Also fires when High Contrast turns on or off, which changes the login card colour.
        _uiSettings.ColorValuesChanged += (_, _) => DispatcherQueue.TryEnqueue(ApplyThemeChrome);
        LoadTheme();
        GameDirBox.Text = _controller.GameDir;
        _tray = new TrayIcon(
            WindowNative.GetWindowHandle(this),
            ToggleWindow,
            () => TrayMenu.For(_controller.TrayStatus, WindowShown),
            () => _ = QuitAsync());
        Render();

        Activated += MainWindow_Activated;
        // Closing quits, through the same confirmation as the tray's 結束 during a game session.
        AppWindow.Closing += (sender, args) =>
        {
            if (_quitting) return;
            args.Cancel = true;
            _ = QuitAsync();
        };
        Closed += (_, _) =>
        {
            _tray?.Dispose();
            _core.Dispose();
        };
    }

    private async void MainWindow_Activated(object sender, WindowActivatedEventArgs args)
    {
        if (_initialized) return;
        _initialized = true;

        _controller.Start(_launchArgs);
        _ = LoadFeedsAsync();
        StartUpdateChecks();

        // Unpackaged, WebView2 would otherwise keep its profile beside the executable.
        var environment = await CoreWebView2Environment.CreateWithOptionsAsync(
            null, Path.Combine(AppDataDir, "WebView2"), null);
        await LoginWebView.EnsureCoreWebView2Async(environment);
        var webView = LoginWebView.CoreWebView2;
        // WebView2 offers saved entries even under autocomplete="off"; the page keeps no credentials.
        webView.Settings.IsGeneralAutofillEnabled = false;
        webView.Settings.IsPasswordAutosaveEnabled = false;

        var webDir = Path.Combine(AppContext.BaseDirectory, "Assets", "web");
        webView.SetVirtualHostNameToFolderMapping(
            "aetheryte.ffxiv.com.tw",
            webDir,
            CoreWebView2HostResourceAccessKind.Allow);

        webView.WebMessageReceived += async (_, msgArgs) =>
        {
            await HandleWebMessageAsync(msgArgs.TryGetWebMessageAsString());
        };
        // The old page and its login end here, not at the next ready.
        webView.NavigationStarting += (_, _) =>
        {
            _page.Gone();
            Render();
        };
        webView.ProcessFailed += (_, _) =>
        {
            _page.Gone();
            Render();
            DispatcherQueue.TryEnqueue(() => LoginWebView.CoreWebView2?.Reload());
        };

        webView.NavigationCompleted += (_, _) => LoginWebView.Opacity = 1;
        await SetPageBackgroundScriptAsync();
        webView.Navigate("https://aetheryte.ffxiv.com.tw/index.html");
    }

    /// <summary>A second launch replaces an idle session and never a busy one (the controller decides).</summary>
    public void Relaunch(string[] launchArgs)
    {
        ShowWindow();
        if (!_initialized) return;
        _launchArgs = launchArgs;
        if (!_controller.Start(launchArgs)) return;
        ResetPage();
        Render();
    }

    private void Render()
    {
        var c = _controller;
        var phase = c.Phase;
        var phaseChanged = phase != _renderedPhase;
        if (phaseChanged) PhaseChanged(_renderedPhase, phase);
        // Only the restart action depends on the launch phase, never on patch progress.
        if (phaseChanged && _updates.Stage == UpdateStage.Ready) RenderUpdate();
        else if (c.SettingsOpen && AboutPage.Visibility == Visibility.Visible) RenderAboutUpdate();
        AccountButton.IsEnabled = c.CanChangeSettings;

        ShowSettings(c.SettingsOpen);
        SyncDirBox.Text = c.SyncDir;
        SyncHint.Text = c.Profile is null ? Words.T("syncset.default") : Words.T("syncset.profile", ("name", c.Profile));
        var syncHelp = Words.T("syncset.about");
        ToolTipService.SetToolTip(SyncInfo, syncHelp);
        AutomationProperties.SetHelpText(SyncInfo, syncHelp);
        GameDirBrowse.IsEnabled = c.CanChangeSettings;
        DefaultUserDirBox.Text = c.DefaultUserDir;
        DefaultUserDirBrowse.IsEnabled = c.CanChangeSettings;
        DefaultUserDirReset.IsEnabled = c.CanChangeSettings;
        DefaultUserDirReset.Visibility = c.DefaultUserDirIsDefault ? Visibility.Collapsed : Visibility.Visible;
        ProfileButton.Content = c.Profile ?? Words.T("common.default");
        ProfileButton.IsEnabled = c.CanChangeSettings && !c.ProfileFromLink;
        ProfileLinkNote.Text = c.ProfileFromLink ? Words.T("profile.from_link", ("name", c.Profile ?? Words.T("common.default"))) : "";
        ProfileLinkNote.Visibility = c.ProfileFromLink ? Visibility.Visible : Visibility.Collapsed;
        GameDirBox.IsReadOnly = !c.CanChangeSettings;
        SettingsErrorBar.Message = c.SettingsError?.Shown ?? "";
        SettingsErrorBar.IsOpen = c.SettingsError is not null;
        SyncBrowse.IsEnabled = c.CanChangeSettings;
        SyncClear.IsEnabled = c.CanChangeSettings;

        switch (phase)
        {
            case LaunchPhase.Idle:
                ShowProgress(Words.T("login.preparing"), spinner: false);
                SetAction(Words.T("login.preparing"), MainAction.None);
                break;
            case LaunchPhase.CheckingUpdate:
                ShowProgress(Words.T("patch.checking"), spinner: true);
                SetAction(Words.T("update.checking"), MainAction.None);
                break;
            case LaunchPhase.AwaitingInstall when c.Offer is { } offer:
                ShowProgress(
                    Words.T(
                        offer.Resume ? "patch.install_offer_resume" : "patch.install_offer",
                        ("folder", c.GameDir.Trim()),
                        ("download", SizeText(offer.DownloadBytes)),
                        ("size", SizeText(offer.InstalledBytes))),
                    spinner: false);
                SetAction(Words.T(offer.Resume ? "patch.install_resume" : "patch.install"), MainAction.Install);
                break;
            case LaunchPhase.Patching:
                ShowPatch(c);
                // The core cannot pause yet, so the pause button stays disabled.
                SetAction(Words.T("patch.pause"), MainAction.None);
                break;
            case LaunchPhase.Syncing:
                ShowProgress(Words.T("sync.running"), spinner: true);
                SetAction(Words.T("sync.running_short"), MainAction.None);
                break;
            case LaunchPhase.Ready:
                ShowPanel(LoginWebView);
                SetStatusLine(_page.Ready && !_page.RecaptchaLoaded ? Words.T("login.verify_missing") : null);
                SetAction(Words.T("login.start"), MainAction.Launch);
                break;
            case LaunchPhase.LoggingIn:
                ShowPanel(LoginWebView);
                // The progress replaces the version line; the button keeps its text.
                SetStatusLine(null);
                SetAction(Words.T("login.start"), MainAction.None);
                break;
            case LaunchPhase.GameRunning:
                PidText.Text = string.IsNullOrEmpty(_email) ? $"PID {c.GamePid}" : $"{_email} · PID {c.GamePid}";
                RunningNote.Text = Words.T(c.SyncDir.Length > 0 ? "running.closes_sync" : "running.closes");
                ShowPanel(RunningPanel);
                SetStatusLine(null);
                SetAction(Words.T("running.hide"), MainAction.Hide);
                break;
            case LaunchPhase.Conflict:
                if (!ReferenceEquals(_renderedConflicts, c.ConflictFiles)) ShowConflict(c.ConflictFiles);
                ShowPanel(ConflictPanel);
                SetStatusLine(null);
                SetAction(Words.T("common.apply"), MainAction.Apply);
                break;
            default:
                ShowProgress(c.FailureMessage?.Shown ?? Words.T("common.unknown_error"), spinner: false);
                SetAction(Words.T("common.retry"), MainAction.Retry);
                break;
        }
        UpdateVersionLine(c);

        // A run that ended early leaves the icon for its notification, but it must not say the game runs.
        _tray?.Show(c.TrayTooltip);

        var locked = c.PageLocked;
        if (_page.Ready && _pageLocked != locked)
        {
            _pageLocked = locked;
            PostToPage(LockMessage(locked));
        }
    }

    /// <summary>Edges the view acts on once: the tray and play timer, and the page after the game.</summary>
    private void PhaseChanged(LaunchPhase from, LaunchPhase to)
    {
        _renderedPhase = to;
        if (to != LaunchPhase.LoggingIn) _signingIn = false;
        if (to == LaunchPhase.GameRunning)
        {
            StartPlayTimer();
            _ = HandOffToGameWindowAsync();
        }
        else if (from == LaunchPhase.GameRunning)
        {
            _gameWindowCts?.Cancel();
            StopPlayTimer();
            ResetPage();
        }
        if (to == LaunchPhase.Ready) FillPage(changed: false);
        // After a failed login the code sent is used up; the next try needs the next one.
        if (!OneTimeCode.Wanted(from) && OneTimeCode.Wanted(to)) FillTotp();
    }

    private CancellationTokenSource? _gameWindowCts;

    /// <summary>Grants foreground focus to the game and hides the launcher once its window appears.</summary>
    private async Task HandOffToGameWindowAsync()
    {
        _gameWindowCts?.Cancel();
        var cts = new CancellationTokenSource();
        _gameWindowCts = cts;
        var pid = _controller.GamePid;
        if (pid is { } p) AllowSetForegroundWindow(p);
        var hwnd = await _controller.WaitForGameWindowAsync(TimeSpan.FromSeconds(10), cts.Token);
        if (cts.IsCancellationRequested || _controller.Phase != LaunchPhase.GameRunning) return;
        if (hwnd != 0)
        {
            if (pid is { } p2) AllowSetForegroundWindow(p2);
            SetForegroundWindow(hwnd);
        }
        AppWindow.Hide();
    }

    private void ShowProgress(string message, bool spinner)
    {
        SetLiveText(ProgressTitle, message);
        PatchProgress.IsIndeterminate = spinner;
        PatchProgress.Visibility = spinner ? Visibility.Visible : Visibility.Collapsed;
        ProgressDetail.Visibility = Visibility.Collapsed;
        SetStatusLine(null);
        ShowPanel(ProgressPanel);
    }

    private void ShowPatch(LaunchController c)
    {
        ShowPanel(ProgressPanel);
        SetStatusLine(null);
        PatchProgress.Visibility = Visibility.Visible;
        var verb = Words.T(c.InstallingGame ? "patch.installing" : "patch.updating");
        if (c.PatchProgress is not { } p || p.Stage == "checking")
        {
            SetLiveText(ProgressTitle, c.PatchProgress is null ? $"{verb}…" : Words.T("patch.checking"));
            PatchProgress.IsIndeterminate = true;
            ProgressDetail.Visibility = Visibility.Collapsed;
            return;
        }
        var total = Math.Max(1, p.Total);
        PatchProgress.IsIndeterminate = false;
        PatchProgress.Value = (double)p.Downloaded / total;
        ProgressDetail.Visibility = Visibility.Visible;
        (string, string)[] place = [("progress", verb), ("n", $"{p.Index + 1}"), ("total", $"{p.Count}")];
        if (p.Stage == "applying")
        {
            SetLiveText(ProgressTitle, Words.T("patch.applying", place));
            ProgressLeft.Text = p.Name;
            ProgressRight.Text = "";
            return;
        }
        SetLiveText(ProgressTitle, Words.T("patch.file", place));
        ProgressLeft.Text = $"{p.Downloaded * 100 / total}% · {SizeText(p.Downloaded)} / {SizeText(total)}";
        var parts = new List<string>();
        if (p.BytesPerSecond > 0) parts.Add($"{SizeText(p.BytesPerSecond)}/s");
        if (p.EtaSeconds is { } eta) parts.Add(DurationText(eta));
        ProgressRight.Text = string.Join(" · ", parts);
    }

    /// <summary>GB above one GiB, else MB, in the binary units Explorer shows.</summary>
    private static string SizeText(long bytes) => bytes >= 1L << 30
        ? $"{bytes / (double)(1L << 30):0.0} GB"
        : $"{bytes / (double)(1L << 20):0.0} MB";

    private static string DurationText(long seconds) => seconds switch
    {
        < 60 => Words.T("patch.left_soon"),
        < 3600 => Words.T("patch.left_minutes", ("minutes", $"{(seconds + 59) / 60}")),
        _ => Words.T("patch.left_hours", ("hours", $"{seconds / 3600}"), ("minutes", $"{seconds % 3600 / 60}")),
    };

    private void ShowPanel(UIElement panel)
    {
        foreach (var candidate in new UIElement[] { LoginWebView, ProgressPanel, RunningPanel, ConflictPanel })
        {
            candidate.Visibility = candidate == panel ? Visibility.Visible : Visibility.Collapsed;
        }
        PlaceScene();
    }

    private void SetStatusLine(string? text)
    {
        SetLiveText(StatusLine, text ?? "");
        StatusLine.Visibility = string.IsNullOrEmpty(text) ? Visibility.Collapsed : Visibility.Visible;
    }

    /// <summary>Narrator reads a LiveSetting text only when the change is announced.</summary>
    private static void SetLiveText(TextBlock block, string text)
    {
        if (block.Text == text) return;
        block.Text = text;
        if (text.Length > 0)
        {
            FrameworkElementAutomationPeer.FromElement(block)?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
        }
    }

    /// <summary>Login progress, else the patch "a → b" or that "a" is the latest; hidden until known.</summary>
    private void UpdateVersionLine(LaunchController c)
    {
        var text = VersionLine.For(
            c.Phase, c.GameSessionActive, c.LaunchingGame, _signingIn, _page.Ready, c.GameVersion, c.PatchTarget);
        SetLiveText(VersionText, text ?? "");
        VersionText.Visibility = text is null ? Visibility.Collapsed : Visibility.Visible;
        PlaceScene();
    }

    private string _actionLabel = "";
    private bool? _primaryAction;

    private void SetAction(string label, MainAction action)
    {
        _action = action;
        _actionLabel = label;
        RenderLaunchButton();
        var primary = action is MainAction.Launch or MainAction.Install || _controller.Phase == LaunchPhase.LoggingIn;
        if (_primaryAction != primary)
        {
            LaunchButton.Style = MoreButton.Style = ActionStyle(primary);
            _primaryAction = primary;
        }
        UpdateActionEnabled();
    }

    /// <summary>The label, after a fingerprint while a locked account waits for Windows Hello.</summary>
    private void RenderLaunchButton()
    {
        var unlock = _controller.Phase is LaunchPhase.Ready or LaunchPhase.LoggingIn && WaitsForUnlock();
        if (!unlock)
        {
            if (LaunchButton.Content as string != _actionLabel) LaunchButton.Content = _actionLabel;
            return;
        }
        if (LaunchButton.Content is StackPanel { Tag: string shown } && shown == _actionLabel) return;
        LaunchButton.Content = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 8,
            Tag = _actionLabel,
            Children =
            {
                new FontIcon { Glyph = "\uE928", FontSize = 16 },
                new TextBlock { Text = _actionLabel },
            },
        };
        AutomationProperties.SetName(LaunchButton, _actionLabel);
    }

    private void UpdateActionEnabled()
    {
        LaunchButton.IsEnabled = _action switch
        {
            MainAction.None => false,
            MainAction.Launch => _page.CanLaunch,
            MainAction.Apply => _controller.ConflictFiles.All(f => _choices.ContainsKey(f.Path)),
            _ => true,
        };
    }

    private void LaunchButton_Click(object sender, RoutedEventArgs e)
    {
        switch (_action)
        {
            case MainAction.Launch:
                RequestSubmit();
                break;
            case MainAction.Install:
                _controller.InstallGame();
                break;
            case MainAction.Hide:
                AppWindow.Hide();
                break;
            case MainAction.Apply:
                _controller.Resolve(new Dictionary<string, SyncSide>(_choices));
                break;
            case MainAction.Retry:
                _controller.Retry();
                break;
        }
    }

    /// <summary>
    /// Reserves an attempt first; the page answers it once with submit_login or submit_error. A locked
    /// account unlocks before the attempt, so Windows Hello never races the submit timeout.
    /// </summary>
    private async void RequestSubmit()
    {
        if (!_page.CanLaunch || _controller.Phase != LaunchPhase.Ready) return;
        if (!await UnlockForLaunchAsync() || !_page.CanLaunch) return;
        var attempt = _controller.BeginLogin();
        if (attempt == 0) return;
        _loginError = null;
        PostToPage(Json.Object(w =>
        {
            w.WriteString("type", "request_submit");
            w.WriteNumber("attempt", attempt);
        }));
    }

    /// <summary>
    /// One choice per differing file; a file changed on only one side starts on that side. Showing the
    /// same files again, as after a change of language, keeps the choices made.
    /// </summary>
    private void ShowConflict(IReadOnlyList<ConflictFile> files)
    {
        var made = ReferenceEquals(_renderedConflicts, files) ? new Dictionary<string, SyncSide>(_choices) : [];
        _renderedConflicts = files;
        _choices.Clear();
        ConflictList.Children.Clear();
        foreach (var file in files)
        {
            var change = (file.LocalChanged, file.RemoteChanged) switch
            {
                (true, true) => Words.T("sync.both_changed"),
                (true, false) => Words.T(file.Local is null ? "sync.here_deleted" : "sync.here_changed"),
                _ => Words.T(file.Remote is null ? "sync.there_deleted" : "sync.there_changed"),
            };

            var name = new TextBlock { Text = $"{file.Path} · {change}", TextWrapping = TextWrapping.Wrap };
            var radios = new RadioButtons { Header = name, MaxColumns = 2 };
            AutomationPropertiesName(radios, name.Text);
            radios.Items.Add(Words.T("sync.this_computer"));
            radios.Items.Add(Words.T("sync.folder"));
            SyncSide? start = made.TryGetValue(file.Path, out var side) ? side
                : file.LocalChanged == file.RemoteChanged ? null
                : file.LocalChanged ? SyncSide.Local : SyncSide.Remote;
            if (start is { } picked)
            {
                radios.SelectedIndex = picked == SyncSide.Local ? 0 : 1;
                _choices[file.Path] = picked;
            }
            var path = file.Path;
            radios.SelectionChanged += (_, _) =>
            {
                _choices[path] = radios.SelectedIndex == 0 ? SyncSide.Local : SyncSide.Remote;
                UpdateActionEnabled();
            };
            ConflictList.Children.Add(radios);
        }
    }

    private async Task HandleWebMessageAsync(string rawJson)
    {
        using var doc = JsonDocument.Parse(rawJson);
        var root = doc.RootElement;
        var type = Json.String(root, "type");
        var attempt = (int)Json.Long(root, "attempt");
        if (!_page.Accepts(type, attempt)) return;
        switch (type)
        {
            case "ready":
                // A fresh page: forget its predecessor's login and send everything again.
                _pageLocked = null;
                _page.Fresh(root.TryGetProperty("recaptchaLoaded", out var l) && l.ValueKind == JsonValueKind.True);
                SendTheme();
                _loginError = null;
                SendLocale();
                var email = _accounts.Selected?.Email ?? _email;
                if (email.Length > 0) PostToPage(Json.Object(w =>
                {
                    w.WriteString("type", "prefill");
                    w.WriteString("email", email);
                }));
                FillPassword();
                Render();
                return;
            case "validity":
                ShowAccount(Json.String(root, "email") ?? "");
                return;
            case "size":
                if (root.TryGetProperty("height", out var h) && h.TryGetDouble(out var height) && height > 0)
                {
                    LoginWebView.Height = Math.Ceiling(height);
                }
                return;
            case "submit_intent":
                RequestSubmit();
                return;
            case "verifying":
                // reCAPTCHA started; the status line already names the security check.
                _controller.Verifying(attempt);
                return;
            case "submit_error":
                // The page shows its own error; repeating it in the status line would show it twice.
                _controller.CancelLogin(attempt);
                Render();
                return;
            case "open_url":
                if (Feeds.ExternalUri(Json.String(root, "url")) is { } uri) _ = global::Windows.System.Launcher.LaunchUriAsync(uri);
                return;
            case "submit_login":
                break;
            default:
                return;
        }

        var generation = _page.Generation;
        _signingIn = true;
        Render();
        var request = new LoginRequest(
            Json.String(root, "email") ?? "",
            Json.String(root, "password") ?? "",
            Json.String(root, "otp") ?? "",
            Json.String(root, "recaptchaToken") ?? "");
        var (ok, message) = await _controller.SubmitLoginAsync(attempt, request);
        if (generation == _page.Generation) SendLoginResult(ok, message);
    }

    /// <summary>The error the page shows from the last login; sent again in a new language.</summary>
    private Message? _loginError;

    private void SendLoginResult(bool ok, Message? message)
    {
        _loginError = message;
        PostToPage(Json.Object(w =>
        {
            w.WriteString("type", "login_result");
            w.WriteBoolean("ok", ok);
            if (message is not null) w.WriteString("message", message.Shown);
        }));
    }

    private void SendLocale() => PostToPage(Json.Object(w =>
    {
        w.WriteString("type", "locale");
        w.WriteString("value", Words.Language);
        if (_loginError is { } error) w.WriteString("error", error.Shown);
    }));

    private static string LockMessage(bool locked) => Json.Object(w =>
    {
        w.WriteString("type", "lock");
        w.WriteBoolean("value", locked);
    });

    /// <summary>Keeps the email, clears password and OTP, unlocks; the next Render sends the real lock.</summary>
    private void ResetPage()
    {
        _loginError = null;
        PostToPage("""{"type":"reset"}""");
        _pageLocked = false;
        // The reset clears the password; a saved one goes back in for the next launch.
        FillPassword();
    }

    private void PostToPage(string json)
    {
        if (_page.Ready) LoginWebView.CoreWebView2?.PostWebMessageAsJson(json);
    }

    /// <summary>Without a picked account the card shows whatever email the page holds.</summary>
    private void ShowAccount(string email)
    {
        _email = email.Trim();
        RenderAccounts();
    }

    private void StartPlayTimer()
    {
        _gameStarted = DateTime.Now;
        ElapsedText.Text = "00:00:00";
        _playTimer ??= DispatcherQueue.CreateTimer();
        _playTimer.Interval = TimeSpan.FromSeconds(1);
        _playTimer.Tick -= PlayTimer_Tick;
        _playTimer.Tick += PlayTimer_Tick;
        _playTimer.Start();
    }

    private void PlayTimer_Tick(DispatcherQueueTimer sender, object args) =>
        ElapsedText.Text = (DateTime.Now - _gameStarted).ToString(@"hh\:mm\:ss");

    private void StopPlayTimer() => _playTimer?.Stop();

    /// <summary>Shown, and not minimised: what the tray's toggle hides.</summary>
    private bool WindowShown =>
        AppWindow.IsVisible && _presenter.State != OverlappedPresenterState.Minimized;

    /// <summary>Brings the window back from the tray, the taskbar or behind other windows.</summary>
    private void ShowWindow()
    {
        if (_presenter.State == OverlappedPresenterState.Minimized) _presenter.Restore();
        AppWindow.Show();
        Activate();
    }

    private void ToggleWindow()
    {
        if (WindowShown) AppWindow.Hide();
        else ShowWindow();
    }

    /// <summary>Quitting mid-game skips the push, so the user confirms it first.</summary>
    private async Task QuitAsync()
    {
        if (_quitting) return;
        if (_controller.GameSessionActive)
        {
            ShowWindow();
            var dialog = new ContentDialog
            {
                XamlRoot = Content.XamlRoot,
                RequestedTheme = RootGrid.ActualTheme,
                Content = Words.T("app.quit_running"),
                PrimaryButtonText = Words.T("app.quit_short"),
                CloseButtonText = Words.T("common.cancel"),
                DefaultButton = ContentDialogButton.Close,
            };
            // A second 結束 while the question is open is ignored.
            var answer = await ShowAsync(dialog);
            if (answer != ContentDialogResult.Primary) return;
        }
        _quitting = true;
        _updates.InstallOnQuit();
        _tray?.Dispose();
        _tray = null;
        Application.Current.Exit();
    }

    /// <summary>A typed folder applies, and is checked again, once the user leaves the box or presses Enter.</summary>
    private void CommitGameDir()
    {
        var dir = GameDirBox.Text.Trim();
        if (dir == _controller.GameDir || !_controller.ChangeGameDir(dir)) GameDirBox.Text = _controller.GameDir;
    }

    private void GameDirBox_LostFocus(object sender, RoutedEventArgs e) => CommitGameDir();

    private void GameDirBox_KeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == global::Windows.System.VirtualKey.Enter) CommitGameDir();
    }

    private async void BrowseGameDir_Click(object sender, RoutedEventArgs e)
    {
        var folder = await PickFolderAsync();
        if (folder is null) return;
        GameDirBox.Text = _controller.ChangeGameDir(folder) ? folder : _controller.GameDir;
    }

    private async void BrowseSyncDir_Click(object sender, RoutedEventArgs e)
    {
        var folder = await PickFolderAsync();
        if (folder is not null) _controller.ChangeSyncDir(folder);
    }

    private void ClearSyncDir_Click(object sender, RoutedEventArgs e) => _controller.ChangeSyncDir("");

    private async void BrowseDefaultUserDir_Click(object sender, RoutedEventArgs e)
    {
        var folder = await PickFolderAsync();
        if (folder is not null) _controller.ChangeDefaultUserDir(folder);
    }

    private void ResetDefaultUserDir_Click(object sender, RoutedEventArgs e) => _controller.ChangeDefaultUserDir("");

    /// <summary>Lists the profile folders afresh; they can be added outside the app.</summary>
    private void ProfileMenu_Opening(object? sender, object e)
    {
        ProfileMenu.Items.Clear();
        var current = _controller.Profile;
        foreach (var name in new string?[] { null }.Concat(_controller.Profiles()))
        {
            var item = new RadioMenuFlyoutItem
            {
                Text = name ?? Words.T("common.default"),
                GroupName = "Profile",
                IsChecked = string.Equals(name, current, StringComparison.OrdinalIgnoreCase),
            };
            item.Click += (_, _) => _controller.ChangeProfile(name);
            ProfileMenu.Items.Add(item);
        }
        ProfileMenu.Items.Add(new MenuFlyoutSeparator());
        var add = new MenuFlyoutItem { Text = Words.T("profile.new_more") };
        add.Click += async (_, _) => await NameProfileAsync(null);
        ProfileMenu.Items.Add(add);
        if (_controller.Profiles().Count == 0) return;
        ProfileMenu.Items.Add(PerProfile(Words.T("common.rename"), NameProfileAsync));
        ProfileMenu.Items.Add(PerProfile(Words.T("common.delete"), DeleteProfileAsync));
    }

    /// <summary>A submenu that does something to the profile picked in it.</summary>
    private MenuFlyoutSubItem PerProfile(string label, Func<string, Task> act)
    {
        var menu = new MenuFlyoutSubItem { Text = label };
        foreach (var name in _controller.Profiles())
        {
            var item = new MenuFlyoutItem { Text = $"{name}…" };
            item.Click += async (_, _) => await act(name);
            menu.Items.Add(item);
        }
        return menu;
    }

    private async Task DeleteProfileAsync(string name)
    {
        var note = Words.T("profile.delete_about");
        if (_controller.SyncDir.Length > 0) note = Words.Sentences(note, Words.T("profile.delete_sync"));
        var text = new TextBlock { Text = note, TextWrapping = TextWrapping.Wrap };
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = Words.T("profile.delete_title", ("name", name)),
            Content = text,
            PrimaryButtonText = Words.T("common.delete"),
            CloseButtonText = Words.T("common.cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        dialog.PrimaryButtonClick += (_, args) =>
        {
            var hwnd = WindowNative.GetWindowHandle(this);
            if (_controller.DeleteProfile(name, folder => RecycleBin.Send(folder, hwnd)) is not { } problem) return;
            args.Cancel = true;
            text.Text = problem.Shown;
        };
        await ShowAsync(dialog);
    }

    /// <summary>Renames the profile <paramref name="old"/>, or adds one when it is null.</summary>
    private async Task NameProfileAsync(string? old)
    {
        var name = new TextBox { Header = Words.T("common.name"), MaxLength = 32, Text = old ?? "" };
        name.SelectAll();
        var error = new TextBlock
        {
            Style = WindowStyle("DangerTextStyle"),
            TextWrapping = TextWrapping.Wrap,
            Visibility = Visibility.Collapsed,
        };
        var hint = new TextBlock
        {
            Text = Words.T("profile.name_rule"),
            Style = WindowStyle("SettingsDescriptionStyle"),
        };
        if (old is not null)
        {
            var links = Words.T("profile.rename_links");
            hint.Text += "\n" + (_controller.SyncDir.Length > 0 ? Words.Sentences(links, Words.T("profile.rename_sync")) : links);
        }
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = old is null ? Words.T("profile.new") : Words.T("profile.rename_title", ("name", old)),
            Content = new StackPanel { Spacing = 6, Children = { name, hint, error } },
            PrimaryButtonText = Words.T(old is null ? "common.create" : "common.rename"),
            CloseButtonText = Words.T("common.cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        dialog.PrimaryButtonClick += (_, args) =>
        {
            var problem = old is null
                ? _controller.ProfileNameError(name.Text.Trim())
                : _controller.RenameProfile(old, name.Text.Trim());
            if (problem is null && (old is not null || _controller.CreateProfile(name.Text.Trim()))) return;
            // Kept open with the reason; a refusal without one means the launcher just became busy.
            args.Cancel = problem is not null;
            error.Text = problem?.Shown ?? "";
            error.Visibility = problem is null ? Visibility.Collapsed : Visibility.Visible;
        };
        await ShowAsync(dialog);
    }

    private async Task<string?> PickFolderAsync()
    {
        var picker = new FolderPicker();
        picker.FileTypeFilter.Add("*");
        InitializeWithWindow.Initialize(picker, WindowNative.GetWindowHandle(this));
        var folder = await picker.PickSingleFolderAsync();
        return folder?.Path;
    }

    private void OpenGameDir_Click(object sender, RoutedEventArgs e)
    {
        var dir = _controller.GameDir.Trim();
        OpenFolder(
            dir, Words.T("game.folder"), Words.T(dir.Length == 0 ? "common.none_chosen" : "login.folder_missing", ("path", dir)));
    }

    private void OpenGameSettings_Click(object sender, RoutedEventArgs e) => OpenFolder(
        _controller.GameSettingsDir,
        Words.T("login.settings_folder_missing"),
        $"{Words.T("login.settings_folder_hint")}\n{_controller.GameSettingsDir}");

    /// <summary>Opens an existing folder in Explorer; a missing one is reported, never created.</summary>
    private async void OpenFolder(string path, string missingTitle, string missingReason)
    {
        if (string.IsNullOrEmpty(path) || !Directory.Exists(path))
        {
            var missing = new ContentDialog
            {
                XamlRoot = Content.XamlRoot,
                RequestedTheme = RootGrid.ActualTheme,
                Title = missingTitle,
                Content = missingReason,
                CloseButtonText = Words.T("common.ok"),
            };
            await ShowAsync(missing);
            return;
        }
        try
        {
            Process.Start(new ProcessStartInfo { FileName = path, UseShellExecute = true })?.Dispose();
        }
        catch
        {
            // Explorer refused; nothing useful to show.
        }
    }

    private void SettingsButton_Click(object sender, RoutedEventArgs e) => _controller.SettingsOpen = true;

    private void AppTitleBar_BackRequested(TitleBar sender, object args) => _controller.SettingsOpen = false;

    private void ShowSettings(bool show)
    {
        var settingsVisibility = show ? Visibility.Visible : Visibility.Collapsed;
        if (SettingsView.Visibility == settingsVisibility) return;
        var mainVisibility = show ? Visibility.Collapsed : Visibility.Visible;
        MainView.Visibility = mainVisibility;
        WindowArt.Visibility = mainVisibility;
        SettingsView.Visibility = settingsVisibility;
        // RegionButton stays hidden until other regions are supported.
        TitleBarActions.Visibility = mainVisibility;
        AppTitleBar.IsBackButtonVisible = show;
        if (show && SettingsView.SelectedItem is null) SettingsView.SelectedItem = SettingsView.MenuItems[0];
        // Motifs of a theme picked in the settings had no place while the main view was hidden.
        if (!show) QueueSpots();
    }

    /// <summary>Opens settings on the page with this tag.</summary>
    private void OpenSettings(string tag)
    {
        _controller.SettingsOpen = true;
        SettingsView.SelectedItem = SettingsView.MenuItems.OfType<NavigationViewItem>().First(i => (string)i.Tag == tag);
    }

    private void SettingsView_SelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (args.SelectedItem is not NavigationViewItem item) return;
        var tag = item.Tag as string;
        SettingsHeader.Text = item.Content as string ?? "";
        GeneralPage.Visibility = tag == "general" ? Visibility.Visible : Visibility.Collapsed;
        AccountsPage.Visibility = tag == "accounts" ? Visibility.Visible : Visibility.Collapsed;
        GamePage.Visibility = tag == "game" ? Visibility.Visible : Visibility.Collapsed;
        AboutPage.Visibility = tag == "about" ? Visibility.Visible : Visibility.Collapsed;
        if (tag == "about") RenderAboutUpdate();
        if (tag == "accounts") RenderUnlock();
    }

    /// <summary>Puts our title bar buttons 8 DIP left of the caption buttons, at any DPI.</summary>
    private void AlignTitleBarActions()
    {
        if (TitleBarActions.XamlRoot is not { } root || TitleBarActions.ActualWidth == 0) return;
        if (VisualTreeHelper.GetParent(TitleBarActions) is not FrameworkElement slot) return;
        var captionLeft = RootGrid.ActualWidth - AppWindow.TitleBar.RightInset / root.RasterizationScale;
        // The slot's right edge does not move with our margin, so repeated calls agree.
        var slotRight = slot.TransformToVisual(RootGrid).TransformPoint(new Point(slot.ActualWidth, 0)).X;
        var margin = TitleBarActions.Margin;
        var wanted = Math.Round(slotRight - (captionLeft - 8));
        if (Math.Abs(wanted - margin.Right) >= 0.5)
        {
            TitleBarActions.Margin = new Thickness(margin.Left, margin.Top, wanted, margin.Bottom);
            QueueSpots();
        }
    }

    /// <summary>The caption buttons and the page do not follow RequestedTheme on their own.</summary>
    private void ApplyThemeChrome()
    {
        var dark = RootGrid.ActualTheme == ElementTheme.Dark;
        RecolorBrushes();
        RecolorSamples(dark);
        // Solid for the game's themes, over Mica; nothing for the rest and in High Contrast.
        RootGrid.Background = Surfaces is { } surfaces ? new SolidColorBrush(Parse(surfaces.Window)) : null;
        var card = LoginCardColor(dark);
        LoginCard.Background = new SolidColorBrush(card);
        LoginCard.BorderThickness = new Thickness(Surfaces?.FrameWidth ?? 1);
        LoginWebView.DefaultBackgroundColor = card;
        _ = SetPageBackgroundScriptAsync();
        var bar = AppWindow.TitleBar;
        var foreground = dark ? Colors.White : Colors.Black;
        bar.ButtonForegroundColor = foreground;
        bar.ButtonHoverForegroundColor = foreground;
        bar.ButtonPressedForegroundColor = foreground;
        bar.ButtonInactiveForegroundColor = dark ? ColorHelper.FromArgb(0x87, 0xFF, 0xFF, 0xFF) : ColorHelper.FromArgb(0x72, 0, 0, 0);
        bar.ButtonBackgroundColor = Colors.Transparent;
        bar.ButtonInactiveBackgroundColor = Colors.Transparent;
        bar.ButtonHoverBackgroundColor = dark ? ColorHelper.FromArgb(0x15, 0xFF, 0xFF, 0xFF) : ColorHelper.FromArgb(0x09, 0, 0, 0);
        bar.ButtonPressedBackgroundColor = dark ? ColorHelper.FromArgb(0x0B, 0xFF, 0xFF, 0xFF) : ColorHelper.FromArgb(0x06, 0, 0, 0);
        SendTheme();
    }

    /// <summary>Card fills over Mica, or High Contrast's window colour; shared with the page.</summary>
    private global::Windows.UI.Color LoginCardColor(bool dark) => _accessibility.HighContrast
        ? _uiSettings.UIElementColor(UIElementType.Window)
        : Surfaces is { } surfaces ? Parse(surfaces.Card)
        : dark ? ColorHelper.FromArgb(0xFF, 0x33, 0x33, 0x33) : ColorHelper.FromArgb(0xFF, 0xFD, 0xFD, 0xFD);

    /// <summary>The theme's surface colours; High Contrast is a need, so it wins over them.</summary>
    private ThemeSurfaces? Surfaces => _accessibility.HighContrast ? null : _theme.Surfaces;

    /// <summary>Card colour from each document's first frame, before the theme message arrives.</summary>
    private async Task SetPageBackgroundScriptAsync()
    {
        if (LoginWebView.CoreWebView2 is not { } webView) return;
        var card = LoginCardColor(RootGrid.ActualTheme == ElementTheme.Dark);
        var script = $$"""
            (() => {
              const set = () => document.documentElement?.style.setProperty('--ae-page-bg', '#{{card.R:X2}}{{card.G:X2}}{{card.B:X2}}');
              if (document.documentElement) { set(); return; }
              const observer = new MutationObserver(() => { if (document.documentElement) { set(); observer.disconnect(); } });
              observer.observe(document, { childList: true });
            })();
            """;
        var version = ++_pageBackgroundVersion;
        var id = await webView.AddScriptToExecuteOnDocumentCreatedAsync(script);
        // A newer theme change got here first; its colour must win.
        if (version != _pageBackgroundVersion)
        {
            webView.RemoveScriptToExecuteOnDocumentCreated(id);
            return;
        }
        if (_pageBackgroundScript is not null) webView.RemoveScriptToExecuteOnDocumentCreated(_pageBackgroundScript);
        _pageBackgroundScript = id;
    }

    /// <summary>Field colors follow the WinLogin artboard; the focus underline uses the system accent.</summary>
    private void SendTheme()
    {
        if (!_page.Ready) return;
        var dark = RootGrid.ActualTheme == ElementTheme.Dark;
        var accent = !_accessibility.HighContrast && _theme.Accent(dark) is { } colors
            ? Parse(colors.Link)
            : _uiSettings.GetColorValue(dark ? UIColorType.AccentLight2 : UIColorType.AccentDark1);
        var surfaces = Surfaces;
        var card = LoginCardColor(dark);
        PostToPage(Json.Object(w =>
        {
            w.WriteString("type", "theme");
            w.WriteString("platform", "windows");
            w.WriteString("scheme", dark ? "dark" : "light");
            w.WriteStartObject("vars");
            // The page paints the card colour itself; under color-scheme dark WebView2 draws its own canvas.
            w.WriteString("--ae-page-bg", $"#{card.R:X2}{card.G:X2}{card.B:X2}");
            w.WriteString("--ae-font", "\"Segoe UI Variable Text\", \"Segoe UI\", \"Microsoft JhengHei UI\", \"Yu Gothic UI\", sans-serif");
            w.WriteString("--ae-text", surfaces?.Text ?? (dark ? "#FFFFFF" : "#1A1A1A"));
            w.WriteString("--ae-text-secondary", surfaces?.Secondary ?? (dark ? "#C8C8C8" : "#5D5D5D"));
            w.WriteString("--ae-field-bg", surfaces?.Field ?? (dark ? "rgba(255,255,255,0.06)" : "rgba(255,255,255,0.70)"));
            w.WriteString("--ae-field-border", surfaces?.Line ?? (dark ? "rgba(255,255,255,0.08)" : "rgba(0,0,0,0.06)"));
            w.WriteString("--ae-field-border-bottom", surfaces?.Line ?? (dark ? "rgba(255,255,255,0.55)" : "rgba(0,0,0,0.45)"));
            w.WriteString("--ae-focus", $"#{accent.R:X2}{accent.G:X2}{accent.B:X2}");
            w.WriteString("--ae-focus-style", "underline");
            w.WriteString("--ae-icon-cell", dark ? "rgba(255,255,255,0.06)" : "rgba(0,0,0,0.05)");
            w.WriteString("--ae-warning", dark ? "#FCE100" : "#9D5D00");
            w.WriteString("--ae-error", LauncherTheme.ErrorColor(dark));
            w.WriteString("--ae-success", dark ? "#6CCB5F" : "#0F7B0F");
            w.WriteString("--ae-radius", "4px");
            w.WriteString("--ae-field-height", "36px");
            w.WriteEndObject();
        }));
    }

    private static string LauncherVersion() => CoreBridge.Version;

    /// <summary>
    /// Opens 1200 × 860 effective pixels, centred on the work area of the display under the pointer.
    /// The 3:1 banner takes 384 of that; the rest keeps the login card whole. The minimum
    /// keeps the 360-wide card beside a readable news column.
    /// </summary>
    private void SizeWindow()
    {
        GetCursorPos(out var cursor);
        var monitor = MonitorFromPoint(cursor, MonitorDefaultToPrimary);
        var info = new MonitorInfo { Size = Marshal.SizeOf<MonitorInfo>() };
        GetMonitorInfoW(monitor, ref info);
        var scale = GetDpiForMonitor(monitor, 0, out var dpi, out _) == 0 && dpi > 0 ? dpi / 96.0 : 1;
        int Pixels(int effective) => (int)Math.Ceiling(effective * scale);
        var work = info.Work;
        var width = Math.Min(Pixels(1200), work.Right - work.Left);
        var height = Math.Min(Pixels(860), work.Bottom - work.Top);
        AppWindow.MoveAndResize(new RectInt32(
            work.Left + (work.Right - work.Left - width) / 2,
            work.Top + (work.Bottom - work.Top - height) / 2,
            width,
            height));
        _presenter.PreferredMinimumWidth = Pixels(960);
        _presenter.PreferredMinimumHeight = Pixels(760);
        AppWindow.SetPresenter(_presenter);
    }

    private const uint MonitorDefaultToPrimary = 1;

    [StructLayout(LayoutKind.Sequential)]
    private struct CursorPoint
    {
        public int X, Y;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Rect
    {
        public int Left, Top, Right, Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MonitorInfo
    {
        public int Size;
        public Rect Monitor;
        public Rect Work;
        public uint Flags;
    }

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetCursorPos(out CursorPoint point);

    [LibraryImport("user32.dll")]
    private static partial nint MonitorFromPoint(CursorPoint point, uint flags);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetMonitorInfoW(nint monitor, ref MonitorInfo info);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool AllowSetForegroundWindow(uint processId);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetForegroundWindow(nint hWnd);

    [LibraryImport("shcore.dll")]
    private static partial int GetDpiForMonitor(nint monitor, int type, out uint dpiX, out uint dpiY);
}
