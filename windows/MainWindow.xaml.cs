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
    private readonly string[] _launchArgs;
    private readonly CoreBridge _core = new();
    private readonly string _configPath = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Aetheryte",
        "config.json");
    private bool _initialized;
    private bool _loadingConfig;
    private string? _activeProfile;

    public MainWindow(string[] launchArgs)
    {
        _launchArgs = launchArgs;
        InitializeComponent();
        Activated += MainWindow_Activated;
        Closed += (_, _) => _core.Dispose();
    }

    private async void MainWindow_Activated(object sender, WindowActivatedEventArgs args)
    {
        if (_initialized) return;
        _initialized = true;

        LoadConfig();

        var startIntent = BuildJson(w =>
        {
            w.WriteString("type", "start");
            w.WriteStartArray("args");
            foreach (var arg in _launchArgs) w.WriteStringValue(arg);
            w.WriteEndArray();
        });
        _core.DispatchJson(startIntent);
        // M1 skips patching and transitions straight to login.
        _core.DispatchJson("""{"type":"update_checked","needs_patch":false}""");
        _activeProfile = ReadActiveProfile();

        await LoginWebView.EnsureCoreWebView2Async();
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
        StatusText.Text = "請確認遊戲目錄後輸入帳號、密碼與 OTP";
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
        }
        catch
        {
            // Ignore corrupt config on startup; user can re-pick the folder.
        }
        finally
        {
            _loadingConfig = false;
        }
    }

    private void SaveConfig(string gameDir)
    {
        try
        {
            var dir = Path.GetDirectoryName(_configPath);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            var json = BuildJson(w => w.WriteString("gameDir", gameDir));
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
        SaveConfig(GameDirBox.Text.Trim());
    }

    private async void BrowseGameDir_Click(object sender, RoutedEventArgs e)
    {
        var picker = new FolderPicker();
        picker.FileTypeFilter.Add("*");
        InitializeWithWindow.Initialize(picker, WindowNative.GetWindowHandle(this));
        var folder = await picker.PickSingleFolderAsync();
        if (folder is not null)
        {
            GameDirBox.Text = folder.Path;
            SaveConfig(folder.Path);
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
            StatusText.Text = loaded ? "準備登入" : "無法載入 reCAPTCHA Enterprise";
            return;
        }

        if (type != "submit_login") return;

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

        StatusText.Text = $"遊戲已啟動（PID {pid}）";
        SendLoginResult(webView, true, null);
        _ = WatchGameExitAsync(proc);
    }

    private async Task WatchGameExitAsync(Process proc)
    {
        try
        {
            using (proc)
            {
                await proc.WaitForExitAsync();
                var exitCode = proc.ExitCode;
                DispatcherQueue.TryEnqueue(() =>
                {
                    _core.DispatchJson(BuildJson(w =>
                    {
                        w.WriteString("type", "game_exited");
                        w.WriteNumber("exit_code", exitCode);
                    }));
                    _core.DispatchJson("""{"type":"sync_finished"}""");
                    StatusText.Text = $"遊戲已結束（exit {exitCode}）";
                });
            }
        }
        catch
        {
            // Process may have already exited before monitoring attached.
        }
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
