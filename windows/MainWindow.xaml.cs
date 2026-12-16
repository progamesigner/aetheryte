using System.Buffers;
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Web.WebView2.Core;
using Windows.Storage.Pickers;
using WinRT.Interop;

namespace Aetheryte.Windows;

public sealed partial class MainWindow : Window
{
    private enum RetryAction { None, Prepare, Pull, Push }

    private string[] _launchArgs;
    private readonly CoreBridge _core = new();
    private static readonly string AppDataDir = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Aetheryte");
    private readonly string _configPath = Path.Combine(AppDataDir, "config.json");
    private readonly Dictionary<string, string> _choices = [];
    private readonly List<string> _conflictPaths = [];
    private bool _initialized;
    private bool _loadingConfig;
    private bool _gameRunning;
    private bool _conflictAfterGame;
    /// <summary>A pull, push, resolve or login request is in flight.</summary>
    private bool _busy;
    private RetryAction _retry;
    private string? _activeProfile;
    private string? _gameVersion;
    private TrayIcon? _tray;

    public MainWindow(string[] launchArgs)
    {
        _launchArgs = launchArgs;
        InitializeComponent();
        Activated += MainWindow_Activated;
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

        LoadConfig();
        Start();

        // Unpackaged, WebView2 would otherwise keep its profile beside the executable.
        var environment = await CoreWebView2Environment.CreateWithOptionsAsync(
            null, Path.Combine(AppDataDir, "WebView2"), null);
        await LoginWebView.EnsureCoreWebView2Async(environment);
        var webView = LoginWebView.CoreWebView2;

        var webDir = Path.Combine(AppContext.BaseDirectory, "Assets", "web");
        webView.SetVirtualHostNameToFolderMapping(
            "aetheryte.ffxiv.com.tw",
            webDir,
            CoreWebView2HostResourceAccessKind.Allow);

        webView.WebMessageReceived += async (_, msgArgs) =>
        {
            await HandleWebMessageAsync(webView, msgArgs.TryGetWebMessageAsString());
        };

        webView.Navigate("https://aetheryte.ffxiv.com.tw/index.html");
        await PrepareAsync();
    }

    private void Start()
    {
        _core.DispatchJson(BuildJson(w =>
        {
            w.WriteString("type", "start");
            w.WriteStartArray("args");
            foreach (var arg in _launchArgs) w.WriteStringValue(arg);
            w.WriteEndArray();
        }));
        _activeProfile = ReadActiveProfile();
        UpdateSyncHint();
    }

    /// <summary>Same rules as macOS: a new launch replaces an idle session and never a busy one.</summary>
    public async void Relaunch(string[] launchArgs)
    {
        AppWindow.Show();
        Activate();
        if (!_initialized || _busy || _gameRunning || _conflictAfterGame || _retry == RetryAction.Push) return;
        _launchArgs = launchArgs;
        _core.DispatchJson("""{"type":"reset"}""");
        Start();
        LoginWebView.CoreWebView2?.PostWebMessageAsJson("""{"type":"reset"}""");
        await PrepareAsync();
    }

    private string? ReadActiveProfile()
    {
        using var doc = JsonDocument.Parse(_core.StateJson());
        if (doc.RootElement.TryGetProperty("profile", out var prop) && prop.ValueKind == JsonValueKind.String)
        {
            return prop.GetString();
        }
        return null;
    }

    private string? ResolveUserPath()
    {
        if (string.IsNullOrWhiteSpace(_activeProfile)) return null;
        return Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
            ".aetheryte",
            "profiles",
            _activeProfile,
            "ffxivConfig");
    }

    /// <summary>Only profiles sync; without one the game keeps its default settings folder.</summary>
    private bool WriteSyncSpec(Utf8JsonWriter w)
    {
        var syncDir = SyncDirBox.Text;
        var userPath = ResolveUserPath();
        if (string.IsNullOrEmpty(syncDir) || userPath is null) return false;
        w.WriteString("user_path", userPath);
        w.WriteString("store", syncDir);
        w.WriteString("profile", _activeProfile);
        w.WriteString("state_file", Path.Combine(AppDataDir, "sync", $"{_activeProfile}.json"));
        w.WriteString("machine", Environment.MachineName);
        return true;
    }

    private string? SyncSpecJson()
    {
        var enabled = false;
        var json = BuildJson(w => enabled = WriteSyncSpec(w));
        return enabled ? json : null;
    }

    private void UpdateSyncHint()
    {
        SyncHint.Text = _activeProfile is null
            ? "只有指定 profile 時才同步，例如 --profile main 或 aetheryte://launch?profile=main。"
            : string.IsNullOrEmpty(SyncDirBox.Text)
                ? $"Profile「{_activeProfile}」：選擇同步資料夾後，遊戲啟動前取回、結束後上傳。"
                : $"Profile「{_activeProfile}」：遊戲啟動前取回、結束後上傳。FFXIV.cfg 等本機設定不同步。";
    }

    private void LoadConfig()
    {
        _loadingConfig = true;
        try
        {
            if (!File.Exists(_configPath)) return;
            using var doc = JsonDocument.Parse(File.ReadAllText(_configPath, Encoding.UTF8));
            if (doc.RootElement.TryGetProperty("gameDir", out var prop) && prop.ValueKind == JsonValueKind.String)
            {
                GameDirBox.Text = prop.GetString() ?? string.Empty;
            }
            if (doc.RootElement.TryGetProperty("syncDir", out var sync) && sync.ValueKind == JsonValueKind.String)
            {
                SyncDirBox.Text = sync.GetString() ?? string.Empty;
            }
        }
        catch
        {
            // Ignore corrupt config on startup; user can re-pick the folder.
        }
        finally
        {
            if (GameDirBox.Text.Trim().Length == 0) GameDirBox.Text = DefaultGameDir() ?? string.Empty;
            _loadingConfig = false;
        }
    }

    /// <summary>The official TC install folder, %LOCALAPPDATA%\FINAL FANTASY XIV TC.</summary>
    private static string? DefaultGameDir()
    {
        using var doc = JsonDocument.Parse(CoreBridge.DefaultGameDirJson("""{"region":"taiwan"}"""));
        return doc.RootElement.TryGetProperty("result", out var dir) && dir.ValueKind == JsonValueKind.String
            ? dir.GetString()
            : null;
    }

    private void SaveConfig()
    {
        try
        {
            Directory.CreateDirectory(AppDataDir);
            var json = BuildJson(w =>
            {
                w.WriteString("gameDir", GameDirBox.Text.Trim());
                w.WriteString("syncDir", SyncDirBox.Text);
            });
            File.WriteAllText(_configPath, json, Encoding.UTF8);
        }
        catch
        {
            // Best-effort persistence.
        }
    }

    private void GameDirBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_loadingConfig) return;
        SaveConfig();
    }

    private async void BrowseGameDir_Click(object sender, RoutedEventArgs e)
    {
        var folder = await PickFolderAsync();
        if (folder is not null)
        {
            GameDirBox.Text = folder;
            SaveConfig();
            await RestartAsync();
        }
    }

    private async void BrowseSyncDir_Click(object sender, RoutedEventArgs e)
    {
        var folder = await PickFolderAsync();
        if (folder is not null) await SetSyncDirAsync(folder);
    }

    private async void ClearSyncDir_Click(object sender, RoutedEventArgs e) => await SetSyncDirAsync("");

    private async Task SetSyncDirAsync(string folder)
    {
        if (_gameRunning || folder == SyncDirBox.Text) return;
        SyncDirBox.Text = folder;
        SaveConfig();
        UpdateSyncHint();
        // Login only appears after a successful update check, so never pull past a pending one.
        if (!_conflictAfterGame && !_busy && _retry != RetryAction.Prepare) await PullAsync();
    }

    private async Task<string?> PickFolderAsync()
    {
        var picker = new FolderPicker();
        picker.FileTypeFilter.Add("*");
        InitializeWithWindow.Initialize(picker, WindowNative.GetWindowHandle(this));
        var folder = await picker.PickSingleFolderAsync();
        return folder?.Path;
    }

    /// <summary>Returns the core to CheckingUpdate with the same launch arguments, then prepares.</summary>
    private async Task RestartAsync()
    {
        if (!_initialized || _busy || _gameRunning || _conflictAfterGame || _retry == RetryAction.Push) return;
        _core.DispatchJson("""{"type":"reset"}""");
        Start();
        await PrepareAsync();
    }

    /// <summary>Checks the game version and patches it before login; login stays hidden until current.</summary>
    private async Task PrepareAsync()
    {
        var request = PatchRequest(installGame: false);
        _busy = true;
        try
        {
            ShowStatus("正在確認遊戲版本...");
            var reply = await Task.Run(() => CoreBridge.PatchCheckJson(request));
            using var doc = JsonDocument.Parse(reply);
            var root = doc.RootElement;
            if (!IsOk(root))
            {
                PatchFailed("network", ErrorText(root));
                return;
            }
            var result = root.GetProperty("result");
            var needsPatch = result.GetProperty("needs_patch").GetBoolean();
            _gameVersion = result.GetProperty("installed").TryGetProperty("game", out var game)
                ? game.GetString()
                : null;
            var state = result.TryGetProperty("state", out var stateProp) ? stateProp.GetString() : "installed";
            if (state != "installed")
            {
                OfferInstall(
                    state == "installing",
                    result.GetProperty("total_bytes").GetInt64(),
                    result.GetProperty("installed_bytes").GetInt64());
                return;
            }
            _core.DispatchJson(UpdateChecked(needsPatch));
            if (needsPatch && !await PatchAsync(installGame: false)) return;
        }
        finally
        {
            _busy = false;
        }
        await PullAsync();
    }

    /// <summary>Installing the whole game waits for the user: it is about 100 GB.</summary>
    private void OfferInstall(bool resume, long download, long installed)
    {
        var action = resume ? "繼續安裝" : "安裝";
        ShowStatus($"{GameDirBox.Text.Trim()} 還沒有安裝遊戲。{action}需要下載 {SizeText(download)}，安裝後約佔 {SizeText(installed)}。");
        InstallButton.Content = resume ? "繼續安裝遊戲" : "安裝遊戲";
        InstallButton.Visibility = Visibility.Visible;
    }

    private async void Install_Click(object sender, RoutedEventArgs e)
    {
        if (_busy) return;
        _busy = true;
        try
        {
            _core.DispatchJson(UpdateChecked(true));
            if (!await PatchAsync(installGame: true)) return;
        }
        finally
        {
            _busy = false;
        }
        await PullAsync();
    }

    /// <summary>Updates, or installs, the game; false after reporting a failure.</summary>
    private async Task<bool> PatchAsync(bool installGame)
    {
        ShowStatus(installGame ? "正在安裝遊戲..." : "正在更新遊戲...");
        PatchProgress.Value = 0;
        PatchProgress.Visibility = Visibility.Visible;
        var request = PatchRequest(installGame);
        var installed = await Task.Run(() => CoreBridge.PatchInstallJson(
            request,
            json => DispatcherQueue.TryEnqueue(() => ShowPatchProgress(json))));
        PatchProgress.Visibility = Visibility.Collapsed;
        using var installDoc = JsonDocument.Parse(installed);
        if (!IsOk(installDoc.RootElement))
        {
            PatchFailed("patch", ErrorText(installDoc.RootElement));
            return false;
        }
        _core.DispatchJson("""{"type":"patch_finished"}""");
        _gameVersion = ReadGameVersion();
        return true;
    }

    private string PatchRequest(bool installGame) => BuildJson(w =>
    {
        w.WriteString("region", "taiwan");
        w.WriteString("game_dir", GameDirBox.Text.Trim());
        w.WriteBoolean("install_game", installGame);
    });

    private string UpdateChecked(bool needsPatch) => BuildJson(w =>
    {
        w.WriteString("type", "update_checked");
        w.WriteBoolean("needs_patch", needsPatch);
    });

    /// <summary>GB above one GiB, else MB, in the binary units Explorer shows.</summary>
    private static string SizeText(long bytes) => bytes >= 1L << 30
        ? $"{bytes / (double)(1L << 30):0.0} GB"
        : $"{bytes / (double)(1L << 20):0.0} MB";

    private static string DurationText(long seconds) => seconds switch
    {
        < 60 => "不到 1 分鐘",
        < 3600 => $"{(seconds + 59) / 60} 分鐘",
        _ => $"{seconds / 3600} 小時 {seconds % 3600 / 60} 分",
    };

    private void ShowPatchProgress(string json)
    {
        using var doc = JsonDocument.Parse(json);
        var root = doc.RootElement;
        var stage = root.GetProperty("stage").GetString();
        if (stage == "checking")
        {
            StatusText.Text = "正在確認遊戲版本...";
            return;
        }
        var index = root.GetProperty("index").GetInt32() + 1;
        var count = root.GetProperty("count").GetInt32();
        var downloaded = root.GetProperty("downloaded").GetInt64();
        var total = Math.Max(1, root.GetProperty("total").GetInt64());
        PatchProgress.Value = (double)downloaded / total;
        if (stage == "applying")
        {
            StatusText.Text = $"正在套用更新 {index}/{count}：{root.GetProperty("name").GetString()}";
            return;
        }
        var text = $"正在下載更新 {index}/{count}：{SizeText(downloaded)} / {SizeText(total)}";
        if (root.TryGetProperty("bytes_per_second", out var speed) && speed.GetInt64() > 0)
            text += $"，每秒 {SizeText(speed.GetInt64())}";
        if (root.TryGetProperty("eta_seconds", out var eta) && eta.ValueKind == JsonValueKind.Number)
            text += $"，約還要 {DurationText(eta.GetInt64())}";
        StatusText.Text = text;
    }

    private void PatchFailed(string kind, string error)
    {
        var message = $"遊戲更新失敗：{error}";
        PatchProgress.Visibility = Visibility.Collapsed;
        _core.DispatchJson(BuildJson(w =>
        {
            w.WriteString("type", "fail");
            w.WriteString("kind", kind);
            w.WriteString("message", message);
        }));
        _retry = RetryAction.Prepare;
        ShowStatus(message, retry: true);
    }

    private string? ReadGameVersion()
    {
        try
        {
            var path = Path.Combine(GameDirBox.Text.Trim(), "game", "ffxivgame.ver");
            return File.ReadAllText(path).Trim('\uFEFF', ' ', '\r', '\n');
        }
        catch
        {
            return null;
        }
    }

    private static bool IsOk(JsonElement root) => root.TryGetProperty("ok", out var ok) && ok.GetBoolean();

    private static string ErrorText(JsonElement root) =>
        root.TryGetProperty("error", out var e) ? e.GetString() ?? "未知錯誤" : "未知錯誤";

    /// <summary>Before login, so a conflict is settled before the OTP starts its clock.</summary>
    private async Task PullAsync()
    {
        var spec = SyncSpecJson();
        if (spec is null)
        {
            ShowLogin();
            return;
        }
        ShowStatus("正在同步角色設定...");
        _busy = true;
        var reply = await Task.Run(() => CoreBridge.SyncPullJson(spec));
        _busy = false;
        HandleSyncReply(reply, afterGame: false);
    }

    private async Task PushAsync()
    {
        var spec = SyncSpecJson();
        if (spec is null)
        {
            Finish();
            return;
        }
        ShowStatus("正在同步角色設定...");
        _busy = true;
        var reply = await Task.Run(() => CoreBridge.SyncPushJson(spec));
        _busy = false;
        HandleSyncReply(reply, afterGame: true);
    }

    private void HandleSyncReply(string reply, bool afterGame)
    {
        using var doc = JsonDocument.Parse(reply);
        var root = doc.RootElement;
        if (!root.TryGetProperty("ok", out var ok) || !ok.GetBoolean())
        {
            var error = root.TryGetProperty("error", out var e) ? e.GetString() : null;
            var message = $"角色設定同步失敗：{error ?? "未知錯誤"}";
            _retry = afterGame ? RetryAction.Push : RetryAction.Pull;
            if (afterGame)
            {
                _core.DispatchJson(BuildJson(w =>
                {
                    w.WriteString("type", "fail");
                    w.WriteString("kind", "sync");
                    w.WriteString("message", message);
                }));
                Attention(message);
            }
            ShowStatus(message, retry: true);
            return;
        }

        var result = root.GetProperty("result");
        if (result.GetProperty("outcome").GetString() == "conflict")
        {
            ShowConflict(result.GetProperty("files"), afterGame);
            if (afterGame) Attention("角色設定在其他電腦上也改過，請選擇要保留的版本");
        }
        else if (afterGame)
        {
            Finish();
        }
        else
        {
            ShowLogin();
        }
    }

    /// <summary>The game exited and its settings are pushed: nothing is left for the launcher.</summary>
    private void Finish()
    {
        _core.DispatchJson("""{"type":"sync_finished"}""");
        _tray?.Dispose();
        _tray = null;
        Application.Current.Exit();
    }

    private void Attention(string message)
    {
        AppWindow.Show();
        Activate();
        _tray?.Notify(message);
    }

    private void ShowStatus(string message, bool retry = false)
    {
        StatusText.Text = message;
        RetryButton.Visibility = retry ? Visibility.Visible : Visibility.Collapsed;
        InstallButton.Visibility = Visibility.Collapsed;
        LoginWebView.Visibility = Visibility.Collapsed;
        ConflictPanel.Visibility = Visibility.Collapsed;
    }

    private void ShowLogin()
    {
        _retry = RetryAction.None;
        _conflictAfterGame = false;
        StatusText.Text = _gameVersion is null
            ? "請輸入帳號、密碼與 OTP"
            : $"遊戲版本 {_gameVersion}：請輸入帳號、密碼與 OTP";
        RetryButton.Visibility = Visibility.Collapsed;
        InstallButton.Visibility = Visibility.Collapsed;
        ConflictPanel.Visibility = Visibility.Collapsed;
        LoginWebView.Visibility = Visibility.Visible;
    }

    /// <summary>One choice per differing file; a file changed on only one side starts on that side.</summary>
    private void ShowConflict(JsonElement files, bool afterGame)
    {
        _conflictAfterGame = afterGame;
        _choices.Clear();
        _conflictPaths.Clear();
        ConflictList.Children.Clear();
        foreach (var file in files.EnumerateArray())
        {
            var path = file.GetProperty("path").GetString() ?? "";
            var hashBase = Hash(file, "base");
            var local = Hash(file, "local");
            var remote = Hash(file, "remote");
            var localChanged = local != hashBase;
            var remoteChanged = remote != hashBase;
            var change = (localChanged, remoteChanged) switch
            {
                (true, true) => "兩邊都改過",
                (true, false) => local is null ? "這台電腦刪除了" : "這台電腦改過",
                _ => remote is null ? "其他電腦刪除了" : "其他電腦改過",
            };

            var radios = new RadioButtons { Header = $"{path}（{change}）", MaxColumns = 2 };
            radios.Items.Add("這台電腦");
            radios.Items.Add("同步資料夾");
            if (localChanged != remoteChanged)
            {
                radios.SelectedIndex = localChanged ? 0 : 1;
                _choices[path] = localChanged ? "local" : "remote";
            }
            radios.SelectionChanged += (_, _) =>
            {
                _choices[path] = radios.SelectedIndex == 0 ? "local" : "remote";
                ApplyButton.IsEnabled = _conflictPaths.All(_choices.ContainsKey);
            };
            _conflictPaths.Add(path);
            ConflictList.Children.Add(radios);
        }

        StatusText.Text = "兩邊都改過角色設定，請逐一選擇要保留的版本";
        RetryButton.Visibility = Visibility.Collapsed;
        LoginWebView.Visibility = Visibility.Collapsed;
        ConflictPanel.Visibility = Visibility.Visible;
        ApplyButton.IsEnabled = _conflictPaths.All(_choices.ContainsKey);
    }

    private static string? Hash(JsonElement file, string side) =>
        file.TryGetProperty(side, out var value) && value.ValueKind == JsonValueKind.String ? value.GetString() : null;

    private async void Apply_Click(object sender, RoutedEventArgs e)
    {
        var afterGame = _conflictAfterGame;
        var enabled = false;
        var request = BuildJson(w =>
        {
            enabled = WriteSyncSpec(w);
            w.WriteStartObject("choices");
            foreach (var (path, side) in _choices) w.WriteString(path, side);
            w.WriteEndObject();
        });
        if (!enabled) return;
        ShowStatus("正在同步角色設定...");
        _busy = true;
        var reply = await Task.Run(() => CoreBridge.SyncResolveJson(request));
        _busy = false;
        HandleSyncReply(reply, afterGame);
    }

    private async void Retry_Click(object sender, RoutedEventArgs e)
    {
        if (_retry == RetryAction.Push)
        {
            _core.DispatchJson("""{"type":"retry"}""");
            await PushAsync();
        }
        else if (_retry == RetryAction.Prepare)
        {
            _retry = RetryAction.None;
            await RestartAsync();
        }
        else
        {
            await PullAsync();
        }
    }

    private async Task HandleWebMessageAsync(CoreWebView2 webView, string rawJson)
    {
        using var doc = JsonDocument.Parse(rawJson);
        var root = doc.RootElement;
        var type = root.TryGetProperty("type", out var t) ? t.GetString() : null;

        if (type == "ready")
        {
            var loaded = root.TryGetProperty("recaptchaLoaded", out var l) && l.GetBoolean();
            if (!loaded) StatusText.Text = "無法載入 reCAPTCHA Enterprise";
            return;
        }

        if (type != "submit_login") return;
        _busy = true;
        try
        {
            await SubmitLoginAsync(webView, root);
        }
        finally
        {
            _busy = false;
        }
    }

    private async Task SubmitLoginAsync(CoreWebView2 webView, JsonElement root)
    {

        var gameDir = GameDirBox.Text.Trim();
        var gameExe = Path.Combine(gameDir, "game", "ffxiv_dx11.exe");
        if (string.IsNullOrEmpty(gameDir) || !File.Exists(gameExe))
        {
            var msg = $"找不到遊戲執行檔：{gameExe}";
            StatusText.Text = msg;
            SendLoginResult(webView, false, msg);
            return;
        }

        var loginRequest = BuildJson(w =>
        {
            w.WriteString("email", root.GetProperty("email").GetString() ?? "");
            w.WriteString("password", root.GetProperty("password").GetString() ?? "");
            w.WriteString("otp", root.GetProperty("otp").GetString() ?? "");
            w.WriteString("recaptcha_token", root.GetProperty("recaptchaToken").GetString() ?? "");
            w.WriteBoolean("pre_encoded_hex", true);
        });

        StatusText.Text = "正在登入...";
        var loginRespJson = await Task.Run(() => CoreBridge.LoginJson(loginRequest));

        using var loginDoc = JsonDocument.Parse(loginRespJson);
        var loginRoot = loginDoc.RootElement;
        var loginOk = loginRoot.TryGetProperty("ok", out var okEl) && okEl.GetBoolean();
        if (!loginOk)
        {
            var message = loginRoot.TryGetProperty("error", out var errEl)
                ? errEl.GetString() ?? "登入失敗"
                : "登入失敗";
            StatusText.Text = $"登入失敗：{message}";
            SendLoginResult(webView, false, message);
            return;
        }

        var session = loginRoot.GetProperty("session");
        var sessionId = session.GetProperty("session_id").GetString() ?? "";
        var remainSeconds = session.GetProperty("remain_seconds").GetInt64();
        var subType = session.GetProperty("subscription_type").GetInt64();

        _core.DispatchJson(BuildJson(w =>
        {
            w.WriteString("type", "submit_login");
            w.WriteString("email", "");
            w.WriteString("password", "");
            w.WriteString("otp", "");
            w.WriteString("recaptcha_token", "");
        }));
        _core.DispatchJson(BuildJson(w =>
        {
            w.WriteString("type", "login_succeeded");
            w.WriteString("session_id", sessionId);
            w.WriteNumber("remain_seconds", remainSeconds);
            w.WriteNumber("subscription_type", subType);
        }));

        StatusText.Text = "登入成功，正在啟動遊戲...";
        var userPath = ResolveUserPath();
        var launchReq = BuildJson(w =>
        {
            w.WriteString("game_dir", gameDir);
            if (userPath is not null) w.WriteString("user_path", userPath);
            w.WriteString("session_id", sessionId);
            w.WriteBoolean("use_wine", false);
        });

        var launchRespJson = await Task.Run(() => CoreBridge.PrepareLaunchJson(launchReq));
        using var launchDoc = JsonDocument.Parse(launchRespJson);
        var launchRoot = launchDoc.RootElement;
        var launchOk = launchRoot.TryGetProperty("ok", out var lok) && lok.GetBoolean();

        if (!launchOk)
        {
            var message = launchRoot.TryGetProperty("error", out var errEl)
                ? errEl.GetString() ?? "準備啟動遊戲失敗"
                : "準備啟動遊戲失敗";
            StatusText.Text = $"啟動遊戲失敗：{message}";
            SendLoginResult(webView, false, message);
            return;
        }

        var launchInfo = launchRoot.GetProperty("launch");
        var executable = launchInfo.GetProperty("executable").GetString() ?? "";
        var workingDir = launchInfo.GetProperty("working_dir").GetString() ?? "";
        var argList = new List<string>();
        foreach (var item in launchInfo.GetProperty("args").EnumerateArray())
        {
            argList.Add(item.GetString() ?? "");
        }

        Process? proc;
        try
        {
            // UseShellExecute breaks the game out of the MSIX package VFS context.
            proc = Process.Start(new ProcessStartInfo
            {
                FileName = executable,
                WorkingDirectory = workingDir,
                Arguments = FormatWindowsArgs(argList),
                UseShellExecute = true,
            });
        }
        catch (Exception ex)
        {
            StatusText.Text = $"啟動遊戲失敗：{ex.Message}";
            SendLoginResult(webView, false, ex.Message);
            return;
        }

        if (proc is null)
        {
            StatusText.Text = "啟動遊戲失敗：無法取得遊戲行程";
            SendLoginResult(webView, false, "無法取得遊戲行程");
            return;
        }

        var pid = (uint)proc.Id;
        _core.DispatchJson(BuildJson(w =>
        {
            w.WriteString("type", "game_started");
            w.WriteNumber("pid", pid);
        }));

        StatusText.Text = $"遊戲執行中（PID {pid}）";
        SendLoginResult(webView, true, null);
        HideToTray();
        _ = WatchGameExitAsync(proc);
    }

    /// <summary>While the game runs the launcher lives in the notification area only.</summary>
    private void HideToTray()
    {
        _gameRunning = true;
        _tray ??= new TrayIcon(WindowNative.GetWindowHandle(this), () =>
        {
            AppWindow.Show();
            Activate();
        });
        _tray.Show("Aetheryte：遊戲執行中");
        AppWindow.Hide();
    }

    private async Task WatchGameExitAsync(Process proc)
    {
        int exitCode;
        try
        {
            using (proc)
            {
                await proc.WaitForExitAsync();
                exitCode = proc.ExitCode;
            }
        }
        catch
        {
            // Process may have already exited before monitoring attached.
            exitCode = -1;
        }

        DispatcherQueue.TryEnqueue(async () =>
        {
            _gameRunning = false;
            _core.DispatchJson(BuildJson(w =>
            {
                w.WriteString("type", "game_exited");
                w.WriteNumber("exit_code", exitCode);
            }));
            await PushAsync();
        });
    }

    private static string FormatWindowsArgs(IEnumerable<string> args)
    {
        return string.Join(" ", args.Select(a => a.Contains(' ') ? $"\"{a}\"" : a));
    }

    private static void SendLoginResult(CoreWebView2 webView, bool ok, string? message)
    {
        var json = BuildJson(w =>
        {
            w.WriteString("type", "login_result");
            w.WriteBoolean("ok", ok);
            if (message is not null) w.WriteString("message", message);
        });
        webView.PostWebMessageAsJson(json);
    }

    private static string BuildJson(Action<Utf8JsonWriter> writeProps)
    {
        var buf = new ArrayBufferWriter<byte>();
        using (var w = new Utf8JsonWriter(buf))
        {
            w.WriteStartObject();
            writeProps(w);
            w.WriteEndObject();
        }
        return Encoding.UTF8.GetString(buf.WrittenSpan);
    }
}
