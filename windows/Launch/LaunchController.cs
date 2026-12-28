using System.Text.Json;

namespace Aetheryte.Windows;

/// <summary>
/// Drives the Windows launch flow, as macOS's LaunchController does; the window only renders this
/// state and forwards user actions. Changed, Finished and Attention fire on the creating thread's
/// SynchronizationContext when it has one.
/// </summary>
internal sealed class LaunchController
{
    public const string GameDirKey = "gameDir";
    public const string SyncDirKey = "syncDir";
    public const string ProfileKey = "profile";
    public const string DefaultUserDirKey = "defaultUserDir";
    /// <summary>The sync name of the settings used without a profile; no profile may take it.</summary>
    public const string DefaultProfileName = "default";

    private readonly ICore _core;
    private readonly ISettingsStore _settings;
    private readonly IGameLauncher _launcher;
    private readonly string _syncStateDir;
    private readonly string _profilesDir;
    private readonly string _platformUserDir;
    private readonly string _machine;
    private readonly SynchronizationContext? _context;
    private readonly TimeProvider _time;
    private DateTimeOffset _gameStartedAt;
    private IRunningGame? _runningGame;
    /// <summary>Why the last run did not end normally; shown once its settings are pushed.</summary>
    private Message? _gameEndProblem;
    private string[] _arguments = [];
    /// <summary>Set when a push after the game failed, so retrying pushes instead of preparing again.</summary>
    private bool _pushPending;
    /// <summary>Set when the pull or resolve before login failed, as opposed to the update.</summary>
    private bool _syncFailedBeforeLogin;
    /// <summary>The last attempt id handed out; each press of Launch gets a new one.</summary>
    private int _lastAttempt;
    /// <summary>The attempt still due an answer or signing in; 0 when none. Answers to others are stale.</summary>
    private int _attempt;
    /// <summary>The current attempt's submit_login arrived and the core is checking it.</summary>
    private bool _signingIn;
    /// <summary>Bumped for each login deadline, so only the latest one can end the attempt.</summary>
    private int _deadline;
    private string _gameDir;
    private string _syncDir;
    private string _savedProfile;
    private string _defaultUserDir;

    public LaunchController(
        ICore core,
        ISettingsStore settings,
        IGameLauncher launcher,
        string syncStateDir,
        string profilesDir,
        string defaultUserDir,
        string machine,
        TimeProvider? time = null)
    {
        _core = core;
        _settings = settings;
        _launcher = launcher;
        _syncStateDir = syncStateDir;
        _profilesDir = profilesDir;
        _platformUserDir = defaultUserDir;
        _machine = machine;
        _time = time ?? TimeProvider.System;
        _context = SynchronizationContext.Current;
        var saved = settings.GetString(GameDirKey);
        _gameDir = string.IsNullOrWhiteSpace(saved) ? DefaultGameDir(core) ?? "" : saved;
        _syncDir = settings.GetString(SyncDirKey) ?? "";
        _savedProfile = settings.GetString(ProfileKey) ?? "";
        _defaultUserDir = settings.GetString(DefaultUserDirKey) ?? "";
        Profile = NullIfEmpty(_savedProfile);
    }

    /// <summary>Any state below changed; the window renders all of it again.</summary>
    public event Action? Changed;

    /// <summary>The game exited and its settings are pushed: nothing is left for the launcher to do.</summary>
    public event Action? Finished;

    /// <summary>A finished game needs the user (conflict or failure) while the window may be hidden.</summary>
    public event Action<Message>? Attention;

    public LaunchPhase Phase { get; private set; } = LaunchPhase.Idle;
    public InstallOffer? Offer { get; private set; }
    public IReadOnlyList<ConflictFile> ConflictFiles { get; private set; } = [];
    private string _conflictRevision = "";
    public bool ConflictAfterGame { get; private set; }
    public Message? FailureMessage { get; private set; }
    public uint? GamePid { get; private set; }
    public PatchProgress? PatchProgress { get; private set; }
    /// <summary>The current patch run installs the whole game rather than updating it.</summary>
    public bool InstallingGame { get; private set; }
    /// <summary>The installed game version, known once the update check succeeds.</summary>
    public string? GameVersion { get; private set; }

    /// <summary>Logged in and starting the game; cleared once the login phase ends either way.</summary>
    public bool LaunchingGame { get; private set; }
    /// <summary>The newest base-game version the pending patches reach; null when current.</summary>
    public string? PatchTarget { get; private set; }
    /// <summary>The profile in use: a link's, else the saved one; null is 預設.</summary>
    public string? Profile { get; private set; }

    /// <summary>A --profile or aetheryte:// link chose it; the saved choice stands.</summary>
    public bool ProfileFromLink { get; private set; }

    /// <summary>Game settings without a profile: the chosen folder, else the platform's.</summary>
    public string DefaultUserDir => _defaultUserDir.Length == 0 ? _platformUserDir : _defaultUserDir;

    public bool DefaultUserDirIsDefault => _defaultUserDir.Length == 0;

    /// <summary>The settings page is showing; leaving it is part of asking for attention.</summary>
    public bool SettingsOpen
    {
        get;
        set
        {
            if (field == value) return;
            field = value;
            Notify();
        }
    }

    public string GameDir => _gameDir;

    /// <summary>Why the last folder change was not saved; cleared by the next one that is.</summary>
    public Message? SettingsError { get; private set; }

    public string SyncDir => _syncDir;

    public string GameExecutable => Path.Combine(_gameDir.Trim(), "game", "ffxiv_dx11.exe");

    public bool CanLogin => Phase == LaunchPhase.Ready;

    /// <summary>From game start until its settings are pushed; closing must not quit.</summary>
    public bool GameSessionActive { get; private set; }

    /// <summary>The notification-area tooltip; it follows the session, not the window.</summary>
    public string TrayTooltip => TrayStatus is { } status ? $"Aetheryte · {status}" : "Aetheryte";

    /// <summary>The tray menu's status line, shown only during a game session.</summary>
    public string? TrayStatus => !GameSessionActive ? null
        : Words.T(Phase == LaunchPhase.GameRunning ? "running.title" : "sync.running");

    /// <summary>A run shorter than this did not end normally, whatever its exit code.</summary>
    public static readonly TimeSpan ShortestNormalRun = TimeSpan.FromSeconds(10);

    /// <summary>
    /// Locks the page only while the launcher is busy. The login itself stays unlocked, since a locked
    /// page ignores request_submit and disables its own fields while submitting.
    /// </summary>
    public bool PageLocked => Phase is LaunchPhase.Idle or LaunchPhase.CheckingUpdate or LaunchPhase.Patching
        or LaunchPhase.Syncing or LaunchPhase.GameRunning;

    public bool CanChangeSettings => Phase switch
    {
        LaunchPhase.Ready or LaunchPhase.AwaitingInstall => true,
        LaunchPhase.Failed => !_pushPending,
        LaunchPhase.Conflict => !ConflictAfterGame,
        _ => false,
    };

    /// <summary>The default settings sync too, under the name no profile may take.</summary>
    public SyncSpec? SyncSpec => _syncDir.Length == 0
        ? null
        : new SyncSpec(UserPath(), _syncDir, SyncName, Path.Combine(_syncStateDir, $"{SyncName}.json"), _machine);

    private string SyncName => Profile ?? DefaultProfileName;

    /// <summary>CLI arguments and aetheryte:// URLs go to the core unparsed; false while busy.</summary>
    public bool Start(IReadOnlyList<string> arguments)
    {
        if (Phase != LaunchPhase.Idle && !CanChangeSettings) return false;
        _arguments = [.. arguments];
        Rearm();
        var linked = ReadProfile();
        ProfileFromLink = linked is not null;
        // A link naming default asks for the default settings, not a profile folder called default.
        Profile = linked is null ? NullIfEmpty(_savedProfile) : IsReserved(linked) ? null : linked;
        Run(UpdateGameAsync);
        return true;
    }

    /// <summary>A new folder is checked again before any login; refused while busy.</summary>
    public bool ChangeGameDir(string dir)
    {
        if (!CanChangeSettings) return false;
        if (_gameDir == dir) return true;
        if (!Save(GameDirKey, dir)) return false;
        _gameDir = dir;
        Restart();
        return true;
    }

    /// <summary>
    /// Nothing worked out for the old folder survives a change: its conflict, choices and failure go,
    /// and the pull before login starts over for the new folder (or Ready when sync is off).
    /// </summary>
    public bool ChangeSyncDir(string dir)
    {
        if (!CanChangeSettings) return false;
        if (_syncDir == dir) return true;
        if (!Save(SyncDirKey, dir)) return false;
        _syncDir = dir;
        SyncAgain();
        return true;
    }

    /// <summary>Refused while a link's profile holds for its run; null picks 預設.</summary>
    public bool ChangeProfile(string? name)
    {
        if (!CanChangeSettings || ProfileFromLink) return false;
        var value = name ?? "";
        if (_savedProfile == value) return true;
        if (!Save(ProfileKey, value)) return false;
        _savedProfile = value;
        Profile = NullIfEmpty(value);
        SyncAgain();
        return true;
    }

    /// <summary>Empty restores the platform folder; nothing is moved between the folders.</summary>
    public bool ChangeDefaultUserDir(string dir)
    {
        if (!CanChangeSettings) return false;
        if (dir == _platformUserDir) dir = "";
        if (_defaultUserDir == dir) return true;
        if (!Save(DefaultUserDirKey, dir)) return false;
        _defaultUserDir = dir;
        SyncAgain();
        return true;
    }

    /// <summary>Folders under the profiles folder by name, without the reserved default.</summary>
    public IReadOnlyList<string> Profiles()
    {
        if (!Directory.Exists(_profilesDir)) return [];
        return [.. Directory.EnumerateDirectories(_profilesDir)
            .Select(Path.GetFileName)
            .OfType<string>()
            .Where(name => !IsReserved(name))
            .Order(StringComparer.OrdinalIgnoreCase)];
    }

    /// <summary>Why a profile cannot take this name, null when it can; the one being renamed may keep its own.</summary>
    public Message? ProfileNameError(string name, string? renaming = null)
    {
        if (name.Length is 0 or > 32 || !name.All(c => char.IsAsciiLetterOrDigit(c) || c is '-' or '_'))
        {
            return Message.Key("profile.name_bad");
        }
        if (IsReserved(name)) return Message.Key("profile.name_reserved");
        if (!SameName(name, renaming) && Directory.Exists(Path.Combine(_profilesDir, name))) return Message.Key("profile.name_taken");
        return null;
    }

    /// <summary>Creates the profile's settings folder and selects it; false when refused.</summary>
    public bool CreateProfile(string name)
    {
        if (!CanChangeSettings || ProfileFromLink || ProfileNameError(name) is not null) return false;
        try
        {
            ForgetSync(name);
            Directory.CreateDirectory(ProfileUserPath(name));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return false;
        }
        return ChangeProfile(name);
    }

    private static readonly Message ProfilesBusy = Message.Key("profile.busy");

    /// <summary>Renames the profile's folder and keeps it selected if it was; returns why it is refused.</summary>
    public Message? RenameProfile(string old, string name)
    {
        if (!CanChangeSettings || ProfileFromLink) return ProfilesBusy;
        if (old == name) return null;
        if (ProfileNameError(name, renaming: old) is { } refused) return refused;
        try
        {
            ForgetSync(old);
            ForgetSync(name);
            Directory.Move(Path.Combine(_profilesDir, old), Path.Combine(_profilesDir, name));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return Message.Key("profile.rename_failed", ("error", e.Message));
        }
        if (SameName(_savedProfile, old)) ChangeProfile(name);
        return null;
    }

    /// <summary>
    /// Hands the profile's folder to <paramref name="recycle"/>, and picks 預設 if it was selected;
    /// returns why it failed.
    /// </summary>
    public Message? DeleteProfile(string name, Action<string> recycle)
    {
        if (!CanChangeSettings || ProfileFromLink) return ProfilesBusy;
        try
        {
            ForgetSync(name);
            recycle(Path.Combine(_profilesDir, name));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return Message.Key("profile.delete_failed", ("error", e.Message));
        }
        if (SameName(_savedProfile, name)) ChangeProfile(null);
        return null;
    }

    /// <summary>A record left behind would make the next sync under this name upload its files as deleted.</summary>
    private void ForgetSync(string name)
    {
        var record = Path.Combine(_syncStateDir, $"{name}.json");
        if (File.Exists(record)) File.Delete(record);
    }

    private static bool SameName(string a, string? b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);

    private static bool IsReserved(string name) => SameName(name, DefaultProfileName);

    private static string? NullIfEmpty(string value) => value.Length == 0 ? null : value;

    /// <summary>
    /// Nothing worked out for the old settings survives a change: its conflict, choices and failure go,
    /// and the pull before login starts over (or Ready when sync is off).
    /// </summary>
    private void SyncAgain()
    {
        ConflictFiles = [];
        _conflictRevision = "";
        if (WaitsOnSyncBeforeLogin)
        {
            FailureMessage = null;
            _syncFailedBeforeLogin = false;
            Run(PullSettingsAsync);
        }
        else
        {
            // AwaitingInstall and a failed update pull the new folder once the version is checked.
            Notify();
        }
    }

    /// <summary>Whether the phase is the sync before login or its outcome, so a new folder redoes it.</summary>
    private bool WaitsOnSyncBeforeLogin => Phase switch
    {
        LaunchPhase.Ready => true,
        LaunchPhase.Conflict => !ConflictAfterGame,
        LaunchPhase.Failed => _syncFailedBeforeLogin,
        _ => false,
    };

    public void Retry()
    {
        if (Phase != LaunchPhase.Failed) return;
        if (_pushPending)
        {
            _core.DispatchJson("""{"type":"retry"}""");
            Run(PushSettingsAsync);
        }
        else
        {
            Restart();
        }
    }

    /// <summary>Installs the whole game after the user agreed to the offer, then continues to login.</summary>
    public void InstallGame()
    {
        if (Phase != LaunchPhase.AwaitingInstall) return;
        _core.DispatchJson(UpdateChecked(true));
        Run(async () =>
        {
            if (await PatchAsync(installGame: true)) await PullSettingsAsync();
        });
    }

    /// <summary>
    /// Reserves a login attempt when Launch is accepted, before the page validates or runs reCAPTCHA,
    /// so a relaunch cannot switch the profile under it. Returns the attempt id, or 0 when refused.
    /// </summary>
    public int BeginLogin()
    {
        if (Phase != LaunchPhase.Ready) return 0;
        _attempt = ++_lastAttempt;
        _signingIn = false;
        Set(LaunchPhase.LoggingIn);
        Arm(_attempt, SubmitTimeout);
        return _attempt;
    }

    public static readonly Message LoginTimeoutMessage = Message.Key("login.verify_timeout");

    /// <summary>How long the page may take to answer request_submit with verifying.</summary>
    public TimeSpan SubmitTimeout { get; set; } = TimeSpan.FromSeconds(20);

    /// <summary>How long reCAPTCHA may run after verifying, an image challenge included.</summary>
    public TimeSpan VerifyTimeout { get; set; } = TimeSpan.FromSeconds(120);

    /// <summary>An attempt timed out before reaching the core; the host answers it with login_result.</summary>
    public event Action? LoginTimedOut;

    /// <summary>The game's server accepted the login, before the game starts.</summary>
    public event Action? LoggedIn;

    /// <summary>The page's verifying: reCAPTCHA started, so the attempt gets the longer timeout.</summary>
    public void Verifying(int attempt)
    {
        if (IsCurrentAttempt(attempt)) Arm(attempt, VerifyTimeout);
    }

    /// <summary>Replaces the attempt's deadline; an earlier one lapses without effect.</summary>
    private void Arm(int attempt, TimeSpan timeout) => _ = ExpireAsync(attempt, ++_deadline, timeout);

    private async Task ExpireAsync(int attempt, int deadline, TimeSpan timeout)
    {
        await Task.Delay(timeout);
        // Once the core has the login, its own timeout applies.
        if (deadline != _deadline || !IsCurrentAttempt(attempt)) return;
        _attempt = 0;
        Set(LaunchPhase.Ready);
        LoginTimedOut?.Invoke();
    }

    /// <summary>Whether a verifying, submit_login or submit_error with this attempt is current.</summary>
    public bool IsCurrentAttempt(int attempt) => attempt != 0 && attempt == _attempt && !_signingIn;

    /// <summary>The page's submit_error: the attempt ended without a login.</summary>
    public void CancelLogin(int attempt)
    {
        if (!IsCurrentAttempt(attempt)) return;
        _attempt = 0;
        Set(LaunchPhase.Ready);
    }

    /// <summary>
    /// A fresh page or a reset abandons the attempt, whether requested, verifying or signing in.
    /// Once the core accepted the login, the launch goes on.
    /// </summary>
    public void AbandonLogin()
    {
        if (_attempt == 0) return;
        _attempt = 0;
        _signingIn = false;
        if (Phase == LaunchPhase.LoggingIn) Set(LaunchPhase.Ready);
    }

    /// <summary>Handles the page's submit_login; returns what login_result reports.</summary>
    public async Task<(bool Ok, Message? Message)> SubmitLoginAsync(int attempt, LoginRequest request)
    {
        if (Phase != LaunchPhase.LoggingIn || !IsCurrentAttempt(attempt)) return (false, Message.Key("login.not_ready"));
        if (!File.Exists(GameExecutable))
        {
            _attempt = 0;
            Set(LaunchPhase.Ready);
            return (false, Message.Key("login.exe_missing", ("path", GameExecutable)));
        }
        _signingIn = true;

        var loginJson = Json.Object(w =>
        {
            w.WriteString("email", request.Email);
            w.WriteString("password", request.Password);
            w.WriteString("otp", request.Otp);
            w.WriteString("recaptcha_token", request.RecaptchaToken);
            w.WriteBoolean("pre_encoded_hex", true);
        });
        string reply;
        try
        {
            reply = await Background(() => _core.LoginJson(loginJson));
        }
        catch (Exception ex)
        {
            if (attempt != _attempt) return (false, Message.Key("login.cancelled"));
            _attempt = 0;
            _signingIn = false;
            Set(LaunchPhase.Ready);
            return (false, Message.Key("login.failed_with", ("error", ex.Message)));
        }
        if (attempt != _attempt) return (false, Message.Key("login.cancelled"));
        _attempt = 0;
        _signingIn = false;
        string sessionId;
        long remainSeconds, subscriptionType;
        using (var doc = JsonDocument.Parse(reply))
        {
            var root = doc.RootElement;
            if (!Json.IsOk(root) || !root.TryGetProperty("session", out var session))
            {
                Set(LaunchPhase.Ready);
                return (false, Json.Error(root, "login.failed"));
            }
            sessionId = Json.String(session, "session_id") ?? "";
            remainSeconds = Json.Long(session, "remain_seconds");
            subscriptionType = Json.Long(session, "subscription_type");
        }
        LaunchingGame = true;
        LoggedIn?.Invoke();
        Notify();

        _core.DispatchJson(Json.Object(w =>
        {
            w.WriteString("type", "submit_login");
            w.WriteString("email", "");
            w.WriteString("password", "");
            w.WriteString("otp", "");
            w.WriteString("recaptcha_token", "");
        }));
        _core.DispatchJson(Json.Object(w =>
        {
            w.WriteString("type", "login_succeeded");
            w.WriteString("session_id", sessionId);
            w.WriteNumber("remain_seconds", remainSeconds);
            w.WriteNumber("subscription_type", subscriptionType);
        }));

        var userPath = UserPath();
        // The game needs its settings folder; only 打開遊戲設定資料夾 leaves a missing one alone.
        try
        {
            Directory.CreateDirectory(userPath);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            var message = Message.Key("error.create_folder", ("detail", ex.Message));
            Fail("runtime", message);
            return (false, message);
        }
        var gameDir = _gameDir.Trim();
        var launchJson = Json.Object(w =>
        {
            w.WriteString("game_dir", gameDir);
            w.WriteString("user_path", userPath);
            w.WriteString("session_id", sessionId);
            w.WriteBoolean("use_wine", false);
        });
        var prepared = await Background(() => _core.PrepareLaunchJson(launchJson));
        var launch = ParseLaunch(prepared, out var error);
        if (launch is null)
        {
            var message = Message.Key("login.start_failed", ("error", error));
            Fail("runtime", message);
            return (false, message);
        }

        IRunningGame game;
        try
        {
            game = _launcher.Start(launch);
        }
        catch (Exception ex)
        {
            var message = Message.Key("login.start_failed", ("error", ex.Message));
            Fail("runtime", message);
            return (false, message);
        }

        _core.DispatchJson(Json.Object(w =>
        {
            w.WriteString("type", "game_started");
            w.WriteNumber("pid", game.Pid);
        }));
        GamePid = game.Pid;
        _runningGame = game;
        _gameStartedAt = _time.GetUtcNow();
        GameSessionActive = true;
        Set(LaunchPhase.GameRunning);
        Run(() => WatchGameAsync(game));
        return (true, null);
    }

    public Task<nint> WaitForGameWindowAsync(TimeSpan timeout, CancellationToken cancellationToken = default) =>
        _runningGame?.WaitForWindowAsync(timeout, cancellationToken) ?? Task.FromResult<nint>(0);

    /// <summary>Applies the user's choice per conflicting file and pushes the merged settings.</summary>
    public void Resolve(IReadOnlyDictionary<string, SyncSide> choices)
    {
        if (Phase != LaunchPhase.Conflict || SyncSpec is not { } spec) return;
        var afterGame = ConflictAfterGame;
        var request = Json.Object(w =>
        {
            WriteSpec(w, spec);
            w.WriteString("revision", _conflictRevision);
            w.WriteStartObject("choices");
            foreach (var (path, side) in choices) w.WriteString(path, side == SyncSide.Local ? "local" : "remote");
            w.WriteEndObject();
        });
        Set(LaunchPhase.Syncing);
        Run(async () =>
        {
            var reply = await Background(() => _core.SyncResolveJson(request));
            switch (ParseSync(reply, out var files, out var revision, out var error))
            {
                case SyncOutcome.Conflict:
                    ShowConflict(files, revision, afterGame);
                    break;
                case SyncOutcome.Done:
                    if (afterGame) Finish();
                    else Set(LaunchPhase.Ready);
                    break;
                default:
                    var message = Message.Key("sync.failed", ("error", error));
                    _pushPending = afterGame;
                    if (afterGame) Fail("sync", message, rearm: false);
                    else ShowFailure(message, syncBeforeLogin: true);
                    break;
            }
        });
    }

    public Task<IReadOnlyList<WorldStatus>?> FetchWorldsAsync() => FetchAsync(_core.WorldsJson, Feeds.Worlds);

    public Task<NewsFeed?> FetchNewsAsync() => FetchAsync(_core.NewsJson, Feeds.News);

    public Task<IReadOnlyDictionary<string, string>?> FetchLinksAsync() => FetchAsync(_core.RegionLinksJson, Feeds.Links);

    /// <summary>An older core without the feed throws EntryPointNotFoundException: treated as a failed feed.</summary>
    private static async Task<T?> FetchAsync<T>(Func<string, string> call, Func<string, T?> parse) where T : class
    {
        try
        {
            return await Task.Run(() => parse(call(Feeds.Request)));
        }
        catch (Exception)
        {
            return null;
        }
    }

    private void Rearm()
    {
        _core.DispatchJson("""{"type":"reset"}""");
        _core.DispatchJson(Json.Object(w =>
        {
            w.WriteString("type", "start");
            w.WriteStartArray("args");
            foreach (var arg in _arguments) w.WriteStringValue(arg);
            w.WriteEndArray();
        }));
    }

    /// <summary>Runs the whole preparation again: update check, patching and settings pull.</summary>
    private void Restart()
    {
        Rearm();
        Run(UpdateGameAsync);
    }

    /// <summary>Checks the game version and patches before login; login stays closed until it succeeds.</summary>
    private async Task UpdateGameAsync()
    {
        Offer = null;
        Set(LaunchPhase.CheckingUpdate);
        var request = PatchRequest(installGame: false);
        var check = ParseCheck(await Background(() => _core.PatchCheckJson(request)), out var error);
        if (check is null)
        {
            UpdateFailed("network", error);
            return;
        }
        GameVersion = check.Game;
        PatchTarget = check.Target;
        if (check.State != "installed")
        {
            Offer = new InstallOffer(check.State == "installing", check.TotalBytes, check.InstalledBytes);
            Set(LaunchPhase.AwaitingInstall);
            return;
        }
        _core.DispatchJson(UpdateChecked(check.NeedsPatch));
        if (check.NeedsPatch && !await PatchAsync(installGame: false)) return;
        await PullSettingsAsync();
    }

    /// <summary>Updates or installs the game with progress; false once a failure has been reported.</summary>
    private async Task<bool> PatchAsync(bool installGame)
    {
        InstallingGame = installGame;
        PatchProgress = null;
        Set(LaunchPhase.Patching);
        var request = PatchRequest(installGame);
        var reply = await Background(() => _core.PatchInstallJson(request, json => Post(() =>
        {
            PatchProgress = PatchProgress.Parse(json);
            Notify();
        })));
        PatchProgress = null;
        using (var doc = JsonDocument.Parse(reply))
        {
            if (!Json.IsOk(doc.RootElement))
            {
                UpdateFailed("patch", Json.Error(doc.RootElement));
                return false;
            }
        }
        _core.DispatchJson("""{"type":"patch_finished"}""");
        var checkRequest = PatchRequest(installGame: false);
        var after = ParseCheck(await Background(() => _core.PatchCheckJson(checkRequest)), out _);
        GameVersion = after?.Game ?? GameVersion;
        PatchTarget = null;
        return true;
    }

    /// <summary>Leaves the core in CheckingUpdate so Retry can run the whole preparation again.</summary>
    private void UpdateFailed(string kind, Message error)
    {
        var message = Message.Key("patch.failed", ("error", error));
        DispatchFail(kind, message);
        Rearm();
        ShowFailure(message);
    }

    /// <summary>Before login, so a conflict is settled before the OTP starts its clock.</summary>
    private async Task PullSettingsAsync()
    {
        if (SyncSpec is not { } spec)
        {
            Set(LaunchPhase.Ready);
            return;
        }
        Set(LaunchPhase.Syncing);
        var json = SpecJson(spec);
        var reply = await Background(() => _core.SyncPullJson(json));
        switch (ParseSync(reply, out var files, out var revision, out var error))
        {
            case SyncOutcome.Conflict:
                ShowConflict(files, revision, afterGame: false);
                break;
            case SyncOutcome.Done:
                Set(LaunchPhase.Ready);
                break;
            default:
                ShowFailure(Message.Key("sync.failed", ("error", error)), syncBeforeLogin: true);
                break;
        }
    }

    private async Task WatchGameAsync(IRunningGame game)
    {
        int exitCode;
        try
        {
            exitCode = await game.WaitForExitAsync();
        }
        catch (Exception)
        {
            exitCode = -1;
        }
        _core.DispatchJson(Json.Object(w =>
        {
            w.WriteString("type", "game_exited");
            w.WriteNumber("exit_code", exitCode);
        }));
        GamePid = null;
        _runningGame = null;
        // The game exits with 1 even when quit normally, so only the run's length tells a failure.
        _gameEndProblem = _time.GetUtcNow() - _gameStartedAt < ShortestNormalRun
            ? Message.Key("login.quick_exit", ("code", $"{exitCode}"))
            : null;
        await PushSettingsAsync();
    }

    private async Task PushSettingsAsync()
    {
        _pushPending = false;
        if (SyncSpec is not { } spec)
        {
            Finish();
            return;
        }
        Set(LaunchPhase.Syncing);
        var json = SpecJson(spec);
        var reply = await Background(() => _core.SyncPushJson(json));
        switch (ParseSync(reply, out var files, out var revision, out var error))
        {
            case SyncOutcome.Conflict:
                ShowConflict(files, revision, afterGame: true);
                RequestAttention(Message.Key("sync.conflict"));
                break;
            case SyncOutcome.Done:
                Finish();
                break;
            default:
                _pushPending = true;
                Fail("sync", Message.Key("sync.failed", ("error", error)), rearm: false);
                break;
        }
    }

    private void Finish()
    {
        _core.DispatchJson("""{"type":"sync_finished"}""");
        Rearm();
        // The version was checked right before this run; the next launch checks again.
        _core.DispatchJson(UpdateChecked(false));
        GameSessionActive = false;
        if (_gameEndProblem is { } problem)
        {
            // The settings are pushed, but the launcher stays so the user can try again.
            _gameEndProblem = null;
            Fail("runtime", problem, rearm: false);
            return;
        }
        Set(LaunchPhase.Ready);
        Finished?.Invoke();
    }

    /// <summary>A failed push keeps the core in Error so <see cref="Retry"/> returns it to Syncing.</summary>
    private void Fail(string kind, Message message, bool rearm = true)
    {
        DispatchFail(kind, message);
        if (rearm) Rearm();
        ShowFailure(message);
        RequestAttention(message);
    }

    private void DispatchFail(string kind, Message message) => _core.DispatchJson(Json.Object(w =>
    {
        w.WriteString("type", "fail");
        w.WriteString("kind", kind);
        w.WriteString("message", message.Shown);
    }));

    private void RequestAttention(Message message)
    {
        // The panel that needs the user lives on the main page.
        SettingsOpen = false;
        Attention?.Invoke(message);
    }

    private void ShowFailure(Message message, bool syncBeforeLogin = false)
    {
        _syncFailedBeforeLogin = syncBeforeLogin;
        FailureMessage = message;
        Set(LaunchPhase.Failed);
    }

    private void ShowConflict(IReadOnlyList<ConflictFile> files, string revision, bool afterGame)
    {
        ConflictFiles = files;
        _conflictRevision = revision;
        ConflictAfterGame = afterGame;
        Set(LaunchPhase.Conflict);
    }

    private void Set(LaunchPhase phase)
    {
        Phase = phase;
        if (phase != LaunchPhase.LoggingIn) LaunchingGame = false;
        Notify();
    }

    private void Notify() => Changed?.Invoke();

    /// <summary>A folder that cannot be saved is not used either, so a restart cannot bring back another.</summary>
    private bool Save(string key, string value)
    {
        var saved = _settings.SetString(key, value);
        SettingsError = saved ? null : Message.Key("settings.save_unwritable");
        if (!saved) Notify();
        return saved;
    }

    /// <summary>Starts a flow without awaiting it; an unexpected exception ends in Failed, never unobserved.</summary>
    private void Run(Func<Task> work) => _ = RunAsync(work);

    private async Task RunAsync(Func<Task> work)
    {
        try
        {
            await work();
        }
        catch (Exception ex)
        {
            ShowFailure(Message.Key("common.unexpected", ("error", ex.Message)));
        }
    }

    private void Post(Action action)
    {
        if (_context is null) action();
        else _context.Post(_ => action(), null);
    }

    private static Task<T> Background<T>(Func<T> work) => Task.Run(work);

    private string? ReadProfile()
    {
        using var doc = JsonDocument.Parse(_core.StateJson());
        return Json.String(doc.RootElement, "profile");
    }

    /// <summary>The game's user folder (FFXIV.cfg, characters, log): profile's or default.</summary>
    public string GameSettingsDir => UserPath();

    private string UserPath() => Profile is null ? DefaultUserDir : ProfileUserPath(Profile);

    private string ProfileUserPath(string profile) => Path.Combine(_profilesDir, profile, "ffxivConfig");

    private static string? DefaultGameDir(ICore core)
    {
        try
        {
            using var doc = JsonDocument.Parse(core.DefaultGameDirJson(Feeds.Request));
            return Json.String(doc.RootElement, "result");
        }
        catch (JsonException)
        {
            return null;
        }
    }

    private string PatchRequest(bool installGame)
    {
        var gameDir = _gameDir.Trim();
        return Json.Object(w =>
        {
            w.WriteString("region", "taiwan");
            w.WriteString("game_dir", gameDir);
            w.WriteBoolean("install_game", installGame);
        });
    }

    private static string UpdateChecked(bool needsPatch) => Json.Object(w =>
    {
        w.WriteString("type", "update_checked");
        w.WriteBoolean("needs_patch", needsPatch);
    });

    private static void WriteSpec(System.Text.Json.Utf8JsonWriter w, SyncSpec spec)
    {
        w.WriteString("user_path", spec.UserPath);
        w.WriteString("store", spec.Store);
        w.WriteString("profile", spec.Profile);
        w.WriteString("state_file", spec.StateFile);
        w.WriteString("machine", spec.Machine);
    }

    private static string SpecJson(SyncSpec spec) => Json.Object(w => WriteSpec(w, spec));

    private sealed record PatchCheck(
        bool NeedsPatch, string? Game, string? Target, string State, long TotalBytes, long InstalledBytes);

    private static PatchCheck? ParseCheck(string reply, out Message error)
    {
        using var doc = JsonDocument.Parse(reply);
        var root = doc.RootElement;
        error = Json.Error(root);
        if (!Json.IsOk(root) || !root.TryGetProperty("result", out var result)) return null;
        var game = result.TryGetProperty("installed", out var installed) ? Json.String(installed, "game") : null;
        return new PatchCheck(
            result.TryGetProperty("needs_patch", out var needs) && needs.ValueKind == JsonValueKind.True,
            game,
            LatestGamePatch(result),
            Json.String(result, "state") ?? "installed",
            Json.Long(result, "total_bytes"),
            Json.Long(result, "installed_bytes"));
    }

    /// <summary>Base-game patches only: expansions have versions of their own. Versions sort as dates.</summary>
    private static string? LatestGamePatch(JsonElement result)
    {
        if (!result.TryGetProperty("patches", out var patches) || patches.ValueKind != JsonValueKind.Array) return null;
        string? latest = null;
        foreach (var patch in patches.EnumerateArray())
        {
            if (Json.String(patch, "repository") != "game") continue;
            var version = Json.String(patch, "version");
            if (version is not null && string.CompareOrdinal(version, latest) > 0) latest = version;
        }
        return latest;
    }

    private static GameLaunch? ParseLaunch(string reply, out Message error)
    {
        using var doc = JsonDocument.Parse(reply);
        var root = doc.RootElement;
        error = Json.Error(root, "login.prepare_failed");
        if (!Json.IsOk(root) || !root.TryGetProperty("launch", out var launch)) return null;
        var args = new List<string>();
        if (launch.TryGetProperty("args", out var list) && list.ValueKind == JsonValueKind.Array)
        {
            foreach (var arg in list.EnumerateArray()) args.Add(arg.GetString() ?? "");
        }
        return new GameLaunch(Json.String(launch, "executable") ?? "", Json.String(launch, "working_dir") ?? "", args);
    }

    private enum SyncOutcome { Done, Conflict, Failed }

    private static SyncOutcome ParseSync(
        string reply, out IReadOnlyList<ConflictFile> files, out string revision, out Message error)
    {
        files = [];
        revision = "";
        using var doc = JsonDocument.Parse(reply);
        var root = doc.RootElement;
        error = Json.Error(root);
        if (!Json.IsOk(root) || !root.TryGetProperty("result", out var result)) return SyncOutcome.Failed;
        if (Json.String(result, "outcome") != "conflict") return SyncOutcome.Done;
        revision = Json.String(result, "revision") ?? "";
        if (revision.Length == 0) return SyncOutcome.Failed;
        var list = new List<ConflictFile>();
        if (result.TryGetProperty("files", out var entries) && entries.ValueKind == JsonValueKind.Array)
        {
            foreach (var file in entries.EnumerateArray())
            {
                if (!file.TryGetProperty("change", out var value) || Message.Read(value) is not { } change)
                    return SyncOutcome.Failed;
                list.Add(new ConflictFile(
                    Json.String(file, "path") ?? "",
                    Json.String(file, "base"),
                    Json.String(file, "local"),
                    Json.String(file, "remote"),
                    change));
            }
        }
        files = list;
        return SyncOutcome.Conflict;
    }
}
