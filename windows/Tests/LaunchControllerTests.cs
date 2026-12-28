using System.Text.Json.Nodes;
using Xunit;

namespace Aetheryte.Windows.Tests;

/// <summary>Ports macos/Tests/AetheryteKitTests/LaunchControllerTests.swift, plus Windows-only cases.</summary>
public sealed class LaunchControllerTests : IDisposable
{
    private const string ConflictReply =
        """{"ok":true,"result":{"outcome":"conflict","revision":"first","files":[{"path":"FFXIV_CHR01/HOTBAR.DAT","base":"a","local":"b","remote":"c","change":{"key":"sync.both_changed"}}]}}""";

    private readonly string _root = Path.Combine(Path.GetTempPath(), $"aetheryte-tests-{Guid.NewGuid():N}");
    private int _finished;
    private readonly List<string> _attention = [];

    private string DataDir => Path.Combine(_root, "data");
    private string SyncStateDir => Path.Combine(DataDir, "sync");
    private string ProfilesDir => Path.Combine(_root, "profiles");
    private string DefaultUserDir => Path.Combine(_root, "roaming", "ffxivConfig");

    public void Dispose()
    {
        if (Directory.Exists(_root)) Directory.Delete(_root, recursive: true);
    }

    private LaunchController MakeController(
        FakeCore core,
        string gameDir,
        string syncDir = "",
        FakeLauncher? launcher = null,
        MemorySettings? settings = null,
        TimeProvider? time = null)
    {
        settings ??= new MemorySettings();
        settings.SetString(LaunchController.SyncDirKey, syncDir);
        settings.SetString(LaunchController.GameDirKey, gameDir);
        var controller = new LaunchController(
            core, settings, launcher ?? new FakeLauncher(), SyncStateDir, ProfilesDir, DefaultUserDir, "PC",
            time ?? new StepClock(TimeSpan.FromMinutes(1)));
        controller.Finished += () => Interlocked.Increment(ref _finished);
        controller.Attention += message =>
        {
            lock (_attention) _attention.Add(message.Shown);
        };
        return controller;
    }

    /// <summary>A folder with game\ffxiv_dx11.exe, removed with the rest of this test's files.</summary>
    private string GameDir()
    {
        var dir = Path.Combine(_root, "game-install");
        Directory.CreateDirectory(Path.Combine(dir, "game"));
        File.WriteAllBytes(Path.Combine(dir, "game", "ffxiv_dx11.exe"), []);
        return dir;
    }

    private bool ReceivedAttention()
    {
        lock (_attention) return _attention.Count > 0;
    }

    private static async Task WaitFor(Func<bool> condition)
    {
        for (var i = 0; i < 300 && !condition(); i++) await Task.Delay(10);
        Assert.True(condition(), "timed out");
    }

    private static async Task<(bool Ok, string? Message)> Login(LaunchController controller)
    {
        var attempt = controller.BeginLogin();
        Assert.NotEqual(0, attempt);
        var (ok, message) = await controller.SubmitLoginAsync(attempt, new LoginRequest("65", "70", "123456", "t"));
        return (ok, message?.Shown);
    }

    private static JsonObject Intent(string json) => (JsonObject)JsonNode.Parse(json)!;

    private static void AssertIntents(IEnumerable<JsonObject> actual, params string[] expected) =>
        Assert.Equal(
            expected.Select(e => Intent(e).ToJsonString()),
            actual.Select(a => a.ToJsonString()));

    [Fact]
    public async Task RunsGameAndReturnsCoreToAwaitingLogin()
    {
        var core = new FakeCore();
        var launcher = new FakeLauncher();
        var controller = MakeController(core, GameDir(), launcher: launcher);
        Assert.True(controller.Start(["--profile", "raider"]));
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var result = await Login(controller);
        Assert.True(result.Ok);
        await WaitFor(() => _finished == 1);

        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        Assert.Empty(core.SyncCalls);
        Assert.Equal(Path.Combine(ProfilesDir, "raider", "ffxivConfig"), (string?)core.LastPrepare!["user_path"]);
        Assert.Equal(["DEV.TestSID=SID"], launcher.LastLaunch!.Args);
        Assert.Contains(core.Intents, i => i.ToJsonString() == """{"type":"game_started","pid":42}""");
        Assert.Contains(core.Intents, i => i.ToJsonString() == """{"type":"game_exited","exit_code":0}""");
        AssertIntents(
            core.Intents.TakeLast(3),
            """{"type":"reset"}""",
            """{"type":"start","args":["--profile","raider"]}""",
            """{"type":"update_checked","needs_patch":false}""");
    }

    [Fact]
    public async Task PatchesBeforeLoginThenPulls()
    {
        var core = new FakeCore
        {
            CheckReplies =
            [
                """{"ok":true,"result":{"needs_patch":true,"installed":{"game":"2026.11.02.0000.0000"},"patches":[],"total_bytes":10}}""",
                """{"ok":true,"result":{"needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0}}""",
            ],
        };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        Assert.Equal(["check", "install", "check"], core.PatchCalls);
        Assert.Equal(["pull"], core.SyncCalls);
        Assert.Equal("2026.11.05.0000.0000", controller.GameVersion);
        Assert.Null(controller.PatchTarget);
        AssertIntents(
            core.Intents.TakeLast(2),
            """{"type":"update_checked","needs_patch":true}""",
            """{"type":"patch_finished"}""");
    }

    [Fact]
    public async Task PatchTargetComesFromBaseGamePatchesOnly()
    {
        var core = new FakeCore
        {
            CheckGate = new ManualResetEventSlim(false),
            CheckReplies =
            [
                """
                {"ok":true,"result":{"needs_patch":true,"installed":{"game":"2026.11.02.0000.0000"},"total_bytes":10,"patches":[
                  {"repository":"game","version":"2026.11.10.0000.0000","name":"a","url":"u","size":1},
                  {"repository":"ex1","version":"2026.12.01.0000.0000","name":"b","url":"u","size":1}]}}
                """,
            ],
            InstallReply = """{"ok":false,"error":"disk full"}""",
        };
        var controller = MakeController(core, GameDir());
        controller.Start([]);
        core.CheckGate.Set();
        await WaitFor(() => controller.Phase == LaunchPhase.Failed);

        Assert.Equal("2026.11.10.0000.0000", controller.PatchTarget);
        Assert.Equal("遊戲更新失敗：disk full", controller.FailureMessage?.Shown);
    }

    [Theory]
    [InlineData("empty", false)]
    [InlineData("installing", true)]
    public async Task OffersToInstallIntoAnEmptyFolderAndInstallsOnlyWhenAsked(string state, bool resume)
    {
        var core = new FakeCore
        {
            CheckReplies =
            [
                "{\"ok\":true,\"result\":{\"state\":\"" + state + "\",\"needs_patch\":true,\"installed\":{},\"patches\":[],\"total_bytes\":100,\"installed_bytes\":200}}",
                """{"ok":true,"result":{"state":"installed","needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0,"installed_bytes":0}}""",
            ],
        };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.AwaitingInstall);

        var page = new PageGate(controller);
        page.Fresh();
        Assert.False(page.AccountFillDue(changed: true));
        Assert.False(page.AccountRemoved("a", selectedId: "b"));
        var removed = new PageGate(controller);
        Assert.False(removed.AccountFillDue(changed: true));
        removed.Fresh();
        Assert.True(removed.AccountRemoved("b", selectedId: "b"));
        Assert.Equal(new InstallOffer(resume, 100, 200), controller.Offer);
        Assert.False(controller.CanLogin);
        Assert.True(controller.CanChangeSettings);
        Assert.Equal(["check"], core.PatchCalls);
        Assert.DoesNotContain("update_checked", core.IntentTypes);

        controller.InstallGame();
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.False(removed.AccountFillDue(changed: false));
        Assert.False(removed.AccountRemoved("a", selectedId: null));
        Assert.True(removed.AccountRemoved("a", selectedId: "a"));
        Assert.True(page.AccountFillDue(changed: false));
        Assert.False(page.AccountFillDue(changed: false));
        Assert.True(page.AccountFillDue(changed: true));
        Assert.True(page.PasswordFillNow());
        Assert.Equal(["check", "install", "check"], core.PatchCalls);
        Assert.Equal([true], core.InstallGames);
        Assert.Equal("2026.11.05.0000.0000", controller.GameVersion);
        AssertIntents(
            core.Intents.TakeLast(2),
            """{"type":"update_checked","needs_patch":true}""",
            """{"type":"patch_finished"}""");
    }

    [Fact]
    public async Task PasswordFillBeforeReadyDefersUntilReady()
    {
        var core = new FakeCore
        {
            CheckReplies =
            [
                """{"ok":true,"result":{"state":"empty","needs_patch":true,"installed":{},"patches":[],"total_bytes":100,"installed_bytes":0}}""",
                """{"ok":true,"result":{"state":"installed","needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0,"installed_bytes":0}}""",
            ],
        };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.AwaitingInstall);

        var page = new PageGate(controller);
        page.Fresh();
        Assert.False(page.PasswordFillNow());

        controller.InstallGame();
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.True(page.AccountFillDue(changed: false));
        Assert.True(page.PasswordFillNow());
        Assert.False(page.AccountFillDue(changed: false));
    }

    [Fact]
    public async Task WaitForGameWindowReturnsHandleWhileRunningAndZeroAfterExit()
    {
        var launcher = new FakeLauncher(exitAtOnce: false) { WindowHandle = 0x1234 };
        var controller = MakeController(new FakeCore(), GameDir(), launcher: launcher);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal(0, await controller.WaitForGameWindowAsync(TimeSpan.FromSeconds(1)));

        await Login(controller);
        Assert.Equal(LaunchPhase.GameRunning, controller.Phase);
        Assert.Equal((nint)0x1234, await controller.WaitForGameWindowAsync(TimeSpan.FromSeconds(1)));

        launcher.Exit.SetResult(0);
        await WaitFor(() => controller.Phase != LaunchPhase.GameRunning);
        Assert.Equal(0, await controller.WaitForGameWindowAsync(TimeSpan.FromSeconds(1)));
    }

    [Fact]
    public void SuggestsTheDefaultFolderOnlyWhenNoneIsSaved()
    {
        var settings = new MemorySettings();
        var core = new FakeCore { DefaultDir = @"C:\Users\ada\AppData\Local\FINAL FANTASY XIV TC" };
        LaunchController Make() => new(core, settings, new FakeLauncher(), SyncStateDir, ProfilesDir, DefaultUserDir, "PC");

        Assert.Equal(core.DefaultDir, Make().GameDir);
        settings.SetString(LaunchController.GameDirKey, @"D:\Games\FFXIV");
        Assert.Equal(@"D:\Games\FFXIV", Make().GameDir);
    }

    [Fact]
    public async Task FailedUpdateBlocksLoginUntilRetrySucceeds()
    {
        var core = new FakeCore
        {
            CheckReplies =
            [
                """{"ok":false,"error":"patch server unreachable"}""",
                """{"ok":true,"result":{"needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0}}""",
            ],
        };
        var controller = MakeController(core, GameDir());
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Failed);

        Assert.False(controller.CanLogin);
        Assert.Equal(0, controller.BeginLogin());
        AssertIntents(core.Intents.TakeLast(2), """{"type":"reset"}""", """{"type":"start","args":[]}""");

        controller.Retry();
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal(["check", "check"], core.PatchCalls);
        AssertIntents(core.Intents.TakeLast(1), """{"type":"update_checked","needs_patch":false}""");
    }

    [Fact]
    public async Task RejectsLoginWithoutGameExecutable()
    {
        var core = new FakeCore();
        var launcher = new FakeLauncher();
        var controller = MakeController(core, Path.Combine(_root, "missing"), launcher: launcher);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var result = await Login(controller);
        Assert.False(result.Ok);
        Assert.StartsWith("找不到遊戲執行檔", result.Message);
        Assert.Null(launcher.LastLaunch);
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
    }

    [Fact]
    public async Task FailedLoginReturnsToReady()
    {
        var core = new FakeCore { LoginOk = false };
        var controller = MakeController(core, GameDir());
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var result = await Login(controller);
        Assert.Equal((false, "bad otp"), result);
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        Assert.DoesNotContain("login_succeeded", core.IntentTypes);
    }

    [Fact]
    public async Task OnlyAnAcceptedLoginIsReported()
    {
        foreach (var accepted in new[] { false, true })
        {
            var controller = MakeController(new FakeCore { LoginOk = accepted }, GameDir());
            var reported = 0;
            controller.LoggedIn += () => reported++;
            controller.Start([]);
            await WaitFor(() => controller.Phase == LaunchPhase.Ready);
            await Login(controller);
            Assert.Equal(accepted ? 1 : 0, reported);
        }
    }

    [Fact]
    public async Task PullsBeforeLoginAndPushesAfterTheGameThenFinishes()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        Assert.Equal(["pull"], core.SyncCalls);
        Assert.Equal(
            new JsonObject
            {
                ["user_path"] = Path.Combine(ProfilesDir, "raider", "ffxivConfig"),
                ["store"] = "/sync",
                ["profile"] = "raider",
                ["state_file"] = Path.Combine(DataDir, "sync", "raider.json"),
                ["machine"] = "PC",
            }.ToJsonString(),
            core.LastSpec!.ToJsonString());

        Assert.True((await Login(controller)).Ok);
        await WaitFor(() => _finished == 1);
        Assert.Equal(["pull", "push"], core.SyncCalls);
        Assert.Contains("sync_finished", core.IntentTypes);
        Assert.Empty(_attention);
    }

    [Fact]
    public async Task ConflictBeforeLoginBlocksLoginUntilResolved()
    {
        var core = new FakeCore { PullReply = ConflictReply };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Conflict);

        Assert.False(controller.ConflictAfterGame);
        Assert.False(controller.CanLogin);
        Assert.Equal(0, controller.BeginLogin());
        var conflict = Assert.Single(controller.ConflictFiles);
        Assert.True(conflict.LocalChanged && conflict.RemoteChanged);

        controller.Resolve(new Dictionary<string, SyncSide> { ["FFXIV_CHR01/HOTBAR.DAT"] = SyncSide.Local });
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal("""{"FFXIV_CHR01/HOTBAR.DAT":"local"}""", core.LastResolve!["choices"]!.ToJsonString());
        Assert.Equal(0, _finished);
    }

    [Fact]
    public async Task ARefreshedConflictRequiresAnotherChoiceWithItsOwnRevision()
    {
        var core = new FakeCore
        {
            PullReply = ConflictReply,
            ResolveReply = ConflictReply.Replace("first", "second")
                .Replace("\"remote\":\"c\"", "\"remote\":null")
                .Replace("sync.both_changed", "sync.there_deleted"),
        };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Conflict);
        var files = controller.ConflictFiles;
        Assert.Equal(Words.T("sync.both_changed"), Assert.Single(files).Change.Shown);
        controller.Resolve(new Dictionary<string, SyncSide> { ["FFXIV_CHR01/HOTBAR.DAT"] = SyncSide.Remote });
        await WaitFor(() => controller.Phase == LaunchPhase.Conflict && controller.ConflictFiles != files);
        var refreshed = Assert.Single(controller.ConflictFiles);
        Assert.True(refreshed.LocalChanged && refreshed.RemoteChanged);
        Assert.Equal(Words.T("sync.there_deleted"), refreshed.Change.Shown);
        Assert.Equal("first", (string?)core.LastResolve!["revision"]);
        Assert.False(controller.CanLogin);
        core.ResolveReply = """{"ok":true,"result":{"outcome":"pushed"}}""";
        controller.Resolve(new Dictionary<string, SyncSide> { ["FFXIV_CHR01/HOTBAR.DAT"] = SyncSide.Local });
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal("second", (string?)core.LastResolve!["revision"]);
    }

    [Fact]
    public async Task TurningSyncOffDuringAConflictBeforeLoginAllowsLogin()
    {
        var core = new FakeCore { PullReply = ConflictReply };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Conflict);

        Assert.True(controller.ChangeSyncDir(""));
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.True(controller.CanLogin);
    }

    [Fact]
    public async Task ANewSyncFolderDuringAConflictBeforeLoginPullsAgain()
    {
        var core = new FakeCore { PullReply = ConflictReply };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Conflict);
        var pulls = core.SyncCalls.Count;

        core.PullReply = """{"ok":true,"result":{"outcome":"up_to_date"}}""";
        Assert.True(controller.ChangeSyncDir("/other-sync"));
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal(pulls + 1, core.SyncCalls.Count);
        Assert.StartsWith("/other-sync", (string?)core.LastSpec!["store"]);
        Assert.Empty(controller.ConflictFiles);
    }

    [Fact]
    public async Task ASyncFolderChangeIsBusyUntilItsPullAnswers()
    {
        var core = new FakeCore { PullReply = ConflictReply };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Conflict);

        core.PullGate = new ManualResetEventSlim(false);
        core.PullReply = """{"ok":true,"result":{"outcome":"up_to_date"}}""";
        Assert.True(controller.ChangeSyncDir("/second"));
        // Busy at once: neither another folder nor the old conflict's choices get in.
        Assert.Equal(LaunchPhase.Syncing, controller.Phase);
        Assert.False(controller.ChangeSyncDir("/third"));
        controller.Resolve(new Dictionary<string, SyncSide> { ["FFXIV_CHR01/HOTBAR.DAT"] = SyncSide.Local });
        Assert.Null(core.LastResolve);
        Assert.Equal("/second", controller.SyncDir);

        core.PullGate.Set();
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal("/second", controller.SyncDir);
        Assert.Null(core.LastResolve);
    }

    // A sync-folder change from each pre-launch state: Ready and AwaitingInstall are covered by
    // ChangingTheSyncFolder*, Conflict by the two tests above, the three kinds of Failed below.

    [Theory]
    [InlineData("/second")]
    [InlineData("")]
    public async Task AFailedPullIsRedoneForTheNewFolderAtOnce(string newDir)
    {
        var core = new FakeCore { PullReply = """{"ok":false,"error":"store offline"}""" };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Failed);
        var pulls = core.SyncCalls.Count;

        core.PullReply = """{"ok":true,"result":{"outcome":"up_to_date"}}""";
        Assert.True(controller.ChangeSyncDir(newDir));
        Assert.NotEqual(LaunchPhase.Failed, controller.Phase);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal(newDir.Length == 0 ? pulls : pulls + 1, core.SyncCalls.Count);
        if (newDir.Length > 0) Assert.StartsWith(newDir, (string?)core.LastSpec!["store"]);
    }

    [Fact]
    public async Task AFailedResolveNeverAppliesItsChoicesToTheNewFolder()
    {
        var core = new FakeCore
        {
            PullReply = ConflictReply,
            ResolveReply = """{"ok":false,"error":"store offline"}""",
        };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Conflict);
        controller.Resolve(new Dictionary<string, SyncSide> { ["FFXIV_CHR01/HOTBAR.DAT"] = SyncSide.Local });
        await WaitFor(() => controller.Phase == LaunchPhase.Failed);
        var resolves = core.SyncCalls.Count(c => c == "resolve");

        core.PullReply = """{"ok":true,"result":{"outcome":"up_to_date"}}""";
        Assert.True(controller.ChangeSyncDir("/second"));
        Assert.Empty(controller.ConflictFiles);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal(resolves, core.SyncCalls.Count(c => c == "resolve"));
        Assert.StartsWith("/second", (string?)core.LastSpec!["store"]);
    }

    [Fact]
    public async Task AFailedUpdateStillChecksBeforePullingTheNewFolder()
    {
        var core = new FakeCore
        {
            CheckReplies =
            [
                """{"ok":false,"error":"patch server unreachable"}""",
                """{"ok":true,"result":{"needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0}}""",
            ],
        };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Failed);

        Assert.True(controller.ChangeSyncDir("/second"));
        Assert.Equal(LaunchPhase.Failed, controller.Phase);
        Assert.Empty(core.SyncCalls);

        controller.Retry();
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal(["check", "check"], core.PatchCalls);
        Assert.StartsWith("/second", (string?)core.LastSpec!["store"]);
    }

    [Fact]
    public async Task ConflictAfterTheGameAsksForTheUserThenFinishes()
    {
        var core = new FakeCore { PushReplies = [ConflictReply] };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        await Login(controller);
        await WaitFor(ReceivedAttention);
        Assert.Equal(LaunchPhase.Conflict, controller.Phase);

        Assert.True(controller.ConflictAfterGame);
        Assert.Single(_attention);
        Assert.Equal(0, _finished);
        Assert.False(controller.Start(["--profile", "other"]));

        controller.Resolve(new Dictionary<string, SyncSide> { ["FFXIV_CHR01/HOTBAR.DAT"] = SyncSide.Remote });
        await WaitFor(() => _finished == 1);
        Assert.Contains("sync_finished", core.IntentTypes);
    }

    [Fact]
    public async Task AttentionLeavesTheSettingsPage()
    {
        var core = new FakeCore { PushReplies = [ConflictReply] };
        var launcher = new FakeLauncher(exitAtOnce: false);
        var controller = MakeController(core, GameDir(), syncDir: "/sync", launcher: launcher);
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        await Login(controller);
        controller.SettingsOpen = true;

        launcher.Exit.SetResult(0);
        await WaitFor(ReceivedAttention);
        Assert.Equal(LaunchPhase.Conflict, controller.Phase);
        Assert.Single(_attention);
        Assert.False(controller.SettingsOpen);
    }

    [Fact]
    public async Task RetryAfterAFailedPushPushesAgain()
    {
        var core = new FakeCore
        {
            PushReplies =
            [
                """{"ok":false,"error":"sync folder is offline"}""",
                """{"ok":true,"result":{"outcome":"pushed","snapshot":"s"}}""",
            ],
        };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        await Login(controller);
        await WaitFor(ReceivedAttention);
        Assert.Equal(LaunchPhase.Failed, controller.Phase);

        Assert.Single(_attention);
        Assert.False(controller.CanChangeSettings);
        Assert.False(controller.Start([]));

        controller.Retry();
        await WaitFor(() => _finished == 1);
        Assert.Equal(["pull", "push", "push"], core.SyncCalls);
        Assert.Equal(["retry", "sync_finished"], core.IntentTypes.SkipWhile(t => t != "retry").Take(2));
    }

    [Fact]
    public async Task IgnoresNewLaunchArgumentsWhileBusy()
    {
        var gate = new ManualResetEventSlim(false);
        var core = new FakeCore { CheckGate = gate };
        var launcher = new FakeLauncher(exitAtOnce: false);
        var controller = MakeController(core, GameDir(), launcher: launcher);
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.CheckingUpdate);

        var before = core.Intents.Count;
        Assert.False(controller.Start(["--profile", "other"]));
        gate.Set();
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        await Login(controller);
        Assert.Equal(LaunchPhase.GameRunning, controller.Phase);
        Assert.False(controller.Start(["--profile", "other"]));
        Assert.DoesNotContain(core.Intents, i => i.ToJsonString().Contains("other"));
        Assert.True(core.Intents.Count > before);
        launcher.Exit.SetResult(0);
        await WaitFor(() => _finished == 1);
    }

    [Fact]
    public async Task VerifyingCountsAsBusyAndSubmitNeedsIt()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir());
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        // A submit_login the host never asked for (no verifying first) is dropped.
        var stray = await controller.SubmitLoginAsync(1, new LoginRequest("65", "70", "1", "t"));
        Assert.False(stray.Ok);
        Assert.DoesNotContain("submit_login", core.IntentTypes);

        var attempt = controller.BeginLogin();
        Assert.NotEqual(0, attempt);
        var checks = core.PatchCalls.Count;
        var checkedDir = controller.GameDir;
        Assert.False(controller.Start(["--profile", "other"]));
        // An unchecked folder must not reach the launch.
        Assert.False(controller.ChangeGameDir(Path.Combine(_root, "elsewhere")));
        Assert.Equal(checkedDir, controller.GameDir);
        Assert.Equal(LaunchPhase.LoggingIn, controller.Phase);
        Assert.Equal(checks, core.PatchCalls.Count);

        controller.CancelLogin(attempt);
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
    }

    [Fact]
    public async Task GameSettingsAreTheProfileUserFolderElseTheDefaultFolder()
    {
        var settings = new MemorySettings();
        var core = new FakeCore { Profile = null };
        var controller = MakeController(core, GameDir(), settings: settings);
        Assert.Equal(DefaultUserDir, controller.GameSettingsDir);
        Assert.True(controller.DefaultUserDirIsDefault);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var custom = Path.Combine(_root, "elsewhere");
        Assert.True(controller.ChangeDefaultUserDir(custom));
        Assert.Equal(custom, controller.DefaultUserDir);
        Assert.Equal(custom, settings.GetString(LaunchController.DefaultUserDirKey));
        Assert.False(controller.DefaultUserDirIsDefault);
        // Empty restores the platform default.
        Assert.True(controller.ChangeDefaultUserDir(""));
        Assert.Equal(DefaultUserDir, controller.DefaultUserDir);

        core.Profile = "raider";
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal(Path.Combine(ProfilesDir, "raider", "ffxivConfig"), controller.GameSettingsDir);
    }

    [Fact]
    public async Task WithoutAProfileTheGameGetsTheDefaultFolderCreated()
    {
        var core = new FakeCore { Profile = null };
        var controller = MakeController(core, GameDir());
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.False(Directory.Exists(DefaultUserDir));

        Assert.True((await Login(controller)).Ok);
        Assert.Equal(DefaultUserDir, (string?)core.LastPrepare!["user_path"]);
        Assert.True(Directory.Exists(DefaultUserDir));
    }

    [Fact]
    public async Task TheDefaultSettingsSyncUnderTheDefaultName()
    {
        var core = new FakeCore { Profile = null };
        var controller = MakeController(core, GameDir(), syncDir: "/sync");
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        Assert.Equal(["pull"], core.SyncCalls);
        Assert.Equal(DefaultUserDir, (string?)core.LastSpec!["user_path"]);
        Assert.Equal("default", (string?)core.LastSpec!["profile"]);
        Assert.Equal(Path.Combine(DataDir, "sync", "default.json"), (string?)core.LastSpec!["state_file"]);
    }

    [Fact]
    public async Task TheSavedProfileIsUsedUnlessALinkNamesOne()
    {
        var settings = new MemorySettings();
        settings.SetString(LaunchController.ProfileKey, "main");
        var core = new FakeCore { Profile = null };
        var controller = MakeController(core, GameDir(), settings: settings);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal("main", controller.Profile);
        Assert.False(controller.ProfileFromLink);

        core.Profile = "raider";
        Assert.True(controller.Start(["--profile", "raider"]));
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal("raider", controller.Profile);
        Assert.True(controller.ProfileFromLink);
        // A link chooses for this run only, and the picker is not usable meanwhile.
        Assert.Equal("main", settings.GetString(LaunchController.ProfileKey));
        Assert.False(controller.ChangeProfile("main"));
        Assert.Equal("raider", controller.Profile);
    }

    [Fact]
    public async Task ALinkToTheDefaultProfileMeansTheDefaultSettings()
    {
        var settings = new MemorySettings();
        settings.SetString(LaunchController.ProfileKey, "main");
        var core = new FakeCore { Profile = "default" };
        var controller = MakeController(core, GameDir(), syncDir: "/sync", settings: settings);
        controller.Start(["--profile", "default"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        Assert.Null(controller.Profile);
        Assert.True(controller.ProfileFromLink);
        Assert.Equal(DefaultUserDir, (string?)core.LastSpec!["user_path"]);
        Assert.Equal("default", (string?)core.LastSpec!["profile"]);
        Assert.False(Directory.Exists(Path.Combine(ProfilesDir, "default")));
    }

    [Fact]
    public void ProfilesAreTheFoldersInNameOrderExceptDefault()
    {
        foreach (var name in new[] { "beta", "Alpha", "default" }) Directory.CreateDirectory(Path.Combine(ProfilesDir, name));
        File.WriteAllText(Path.Combine(ProfilesDir, "notes.txt"), "");
        var controller = MakeController(new FakeCore(), GameDir());
        Assert.Equal(["Alpha", "beta"], controller.Profiles());
    }

    [Theory]
    [InlineData("main", null)]
    [InlineData("raid-team_2", null)]
    [InlineData("", "名稱只能使用英數字、- 或 _")]
    [InlineData("my profile", "名稱只能使用英數字、- 或 _")]
    [InlineData("設定", "名稱只能使用英數字、- 或 _")]
    [InlineData("abcdefghijklmnopqrstuvwxyz1234567", "名稱只能使用英數字、- 或 _")]
    [InlineData("default", "default 是保留名稱")]
    [InlineData("Default", "default 是保留名稱")]
    [InlineData("existing", "已經有同名的設定檔")]
    public void ProfileNamesAreChecked(string name, string? error)
    {
        Directory.CreateDirectory(Path.Combine(ProfilesDir, "existing"));
        var controller = MakeController(new FakeCore(), GameDir());
        Assert.Equal(error, controller.ProfileNameError(name)?.Shown);
    }

    [Fact]
    public async Task ANewProfileGetsItsFolderAndIsSelected()
    {
        var settings = new MemorySettings();
        var core = new FakeCore { Profile = null };
        var controller = MakeController(core, GameDir(), settings: settings);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        Assert.True(controller.CreateProfile("main"));
        Assert.True(Directory.Exists(Path.Combine(ProfilesDir, "main", "ffxivConfig")));
        Assert.Equal("main", controller.Profile);
        Assert.Equal("main", settings.GetString(LaunchController.ProfileKey));
        Assert.False(controller.CreateProfile("main"));
    }

    /// <summary>Profiles with a settings file each, all with a sync record, on 預設 or the saved one.</summary>
    private async Task<(LaunchController, MemorySettings)> ManagedProfiles(string saved, params string[] names)
    {
        Directory.CreateDirectory(SyncStateDir);
        foreach (var name in names)
        {
            Directory.CreateDirectory(Path.Combine(ProfilesDir, name, "ffxivConfig"));
            File.WriteAllText(Path.Combine(ProfilesDir, name, "ffxivConfig", "FFXIV.cfg"), name);
            File.WriteAllText(Path.Combine(SyncStateDir, $"{name}.json"), "{}");
        }
        var settings = new MemorySettings();
        settings.SetString(LaunchController.ProfileKey, saved);
        var controller = MakeController(new FakeCore { Profile = null }, GameDir(), settings: settings);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        return (controller, settings);
    }

    private IEnumerable<string> SyncRecords() => Directory.GetFiles(SyncStateDir).Select(f => Path.GetFileName(f)!).Order();

    [Fact]
    public async Task RenamingAProfileMovesItsFilesForgetsBothSyncRecordsAndKeepsItSelected()
    {
        var (controller, settings) = await ManagedProfiles("main", "alt", "main");
        File.WriteAllText(Path.Combine(SyncStateDir, "raider.json"), "{}");
        Assert.Equal("已經有同名的設定檔", controller.RenameProfile("main", "ALT")?.Shown);
        Assert.Equal("default 是保留名稱", controller.RenameProfile("main", "Default")?.Shown);
        Assert.Equal(["alt.json", "main.json", "raider.json"], SyncRecords());

        Assert.Null(controller.RenameProfile("main", "raider"));
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal(["alt", "raider"], controller.Profiles());
        Assert.Equal("main", File.ReadAllText(Path.Combine(ProfilesDir, "raider", "ffxivConfig", "FFXIV.cfg")));
        Assert.Equal(["alt.json"], SyncRecords());
        Assert.Equal("raider", controller.Profile);

        // Only the letter case changes.
        Assert.Null(controller.RenameProfile("raider", "Raider"));
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Null(controller.RenameProfile("alt", "crafter"));
        Assert.Equal(["crafter", "Raider"], controller.Profiles());
        Assert.Equal("Raider", settings.GetString(LaunchController.ProfileKey));
    }

    [Fact]
    public async Task DeletingAProfileRecyclesItsFolderAndPicksTheDefaultIfItWasSelected()
    {
        var (controller, settings) = await ManagedProfiles("main", "alt", "main");
        Assert.Equal("無法刪除設定檔：full", controller.DeleteProfile("main", _ => throw new IOException("full"))?.Shown);
        Assert.Equal("main", controller.Profile);
        Assert.Equal(["alt", "main"], controller.Profiles());

        Assert.Null(controller.DeleteProfile("alt", folder => Directory.Delete(folder, recursive: true)));
        Assert.Equal("main", controller.Profile);
        Assert.Null(controller.DeleteProfile("main", folder => Directory.Delete(folder, recursive: true)));
        Assert.Null(controller.Profile);
        Assert.Equal("", settings.GetString(LaunchController.ProfileKey));
        Assert.Empty(controller.Profiles());
        Assert.Empty(SyncRecords());

        // A folder deleted by hand leaves its record; adding the name again must not reuse it.
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        File.WriteAllText(Path.Combine(SyncStateDir, "main.json"), "{}");
        Assert.True(controller.CreateProfile("main"));
        Assert.Empty(SyncRecords());
    }

    [Fact]
    public async Task ALinkKeepsProfilesAsTheyAre()
    {
        Directory.CreateDirectory(Path.Combine(ProfilesDir, "alt"));
        var controller = MakeController(new FakeCore { Profile = "raider" }, GameDir());
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.NotNull(controller.RenameProfile("alt", "b"));
        Assert.NotNull(controller.DeleteProfile("alt", _ => Assert.Fail("recycled")));
        Assert.Equal(["alt"], controller.Profiles());
    }

    [Fact]
    public async Task ChangingTheProfileOrDefaultFolderPullsAgainAndIsRefusedWhileBusy()
    {
        var settings = new MemorySettings();
        var core = new FakeCore { Profile = null, PullReply = ConflictReply };
        var controller = MakeController(core, GameDir(), syncDir: "/sync", settings: settings);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Conflict);

        // The old profile's conflict goes; the new one is pulled.
        core.PullReply = """{"ok":true,"result":{"outcome":"up_to_date"}}""";
        Assert.True(controller.ChangeProfile("main"));
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Empty(controller.ConflictFiles);
        Assert.Equal(["pull", "pull"], core.SyncCalls);
        Assert.Equal("main", (string?)core.LastSpec!["profile"]);

        Assert.True(controller.ChangeProfile(null));
        await WaitFor(() => core.SyncCalls.Count == 3 && controller.Phase == LaunchPhase.Ready);
        Assert.Equal("default", (string?)core.LastSpec!["profile"]);
        Assert.Equal("", settings.GetString(LaunchController.ProfileKey));

        var custom = Path.Combine(_root, "elsewhere");
        Assert.True(controller.ChangeDefaultUserDir(custom));
        await WaitFor(() => core.SyncCalls.Count == 4 && controller.Phase == LaunchPhase.Ready);
        Assert.Equal(custom, (string?)core.LastSpec!["user_path"]);

        var attempt = controller.BeginLogin();
        Assert.False(controller.ChangeProfile("main"));
        Assert.False(controller.ChangeDefaultUserDir(""));
        Assert.Null(controller.Profile);
        controller.CancelLogin(attempt);
    }

    [Fact]
    public async Task AGameThatEndsAtOnceKeepsTheLauncherOpenAndSaysSo()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir(), syncDir: "/sync", time: new StepClock(TimeSpan.FromSeconds(3)));
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        Assert.True((await Login(controller)).Ok);
        await WaitFor(ReceivedAttention);
        Assert.Equal(LaunchPhase.Failed, controller.Phase);
        const string message = "遊戲啟動後立即結束（結束代碼 0），請再試一次。";
        Assert.Equal(message, controller.FailureMessage?.Shown);
        Assert.Equal(["pull", "push"], core.SyncCalls);
        Assert.Equal(0, _finished);
        Assert.Contains(message, _attention);
        Assert.False(controller.GameSessionActive);
        // The run is over, so the tray must stop saying the game runs.
        Assert.Equal("Aetheryte", controller.TrayTooltip);

        // 重試 starts over towards a new launch.
        controller.Retry();
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.Equal(0, _finished);
    }

    [Fact]
    public async Task ALongRunEndsNormallyWhateverItsExitCode()
    {
        var launcher = new FakeLauncher(exitAtOnce: false);
        var controller = MakeController(new FakeCore(), GameDir(), launcher: launcher);
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.True((await Login(controller)).Ok);
        Assert.True(controller.GameSessionActive);
        Assert.Equal("遊戲執行中", controller.TrayStatus);
        Assert.Equal("Aetheryte · 遊戲執行中", controller.TrayTooltip);

        // The game exits with 1 even when the player quits it normally.
        launcher.Exit.SetResult(1);
        await WaitFor(() => _finished == 1);
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        Assert.Null(controller.FailureMessage);
        Assert.False(controller.GameSessionActive);
    }

    [Fact]
    public async Task TheGameSessionLastsUntilItsSettingsArePushed()
    {
        var core = new FakeCore { PushReplies = ["""{"ok":false,"error":"offline"}""", """{"ok":true,"result":{"outcome":"pushed","snapshot":"s"}}"""] };
        var launcher = new FakeLauncher(exitAtOnce: false);
        var controller = MakeController(core, GameDir(), syncDir: "/sync", launcher: launcher);
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.False(controller.GameSessionActive);
        Assert.True((await Login(controller)).Ok);
        Assert.True(controller.GameSessionActive);

        launcher.Exit.SetResult(0);
        await WaitFor(() => controller.Phase == LaunchPhase.Failed);
        // The push failed: quitting now still needs the user's confirmation.
        Assert.True(controller.GameSessionActive);
        Assert.Equal("正在同步角色設定…", controller.TrayStatus);
        controller.Retry();
        await WaitFor(() => _finished == 1);
        Assert.False(controller.GameSessionActive);
        Assert.Null(controller.TrayStatus);
    }

    [Fact]
    public async Task ReservedLoginKeepsItsProfileAgainstARelaunch()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir());
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        // Launch accepted: request_submit is on its way to the page, nothing reported back yet.
        var attempt = controller.BeginLogin();
        Assert.NotEqual(0, attempt);
        core.Profile = "other";
        Assert.False(controller.Start(["--profile", "other"]));
        Assert.Equal("raider", controller.Profile);

        var result = await controller.SubmitLoginAsync(attempt, new LoginRequest("65", "70", "1", "t"));
        Assert.True(result.Ok);
        Assert.Equal(Path.Combine(ProfilesDir, "raider", "ffxivConfig"), (string?)core.LastPrepare!["user_path"]);
        await WaitFor(() => _finished == 1);
    }

    [Fact]
    public async Task PageStaysUnlockedThroughTheLoginAndLocksWhileBusy()
    {
        var gate = new ManualResetEventSlim(false);
        var core = new FakeCore { CheckGate = gate };
        var launcher = new FakeLauncher(exitAtOnce: false);
        var controller = MakeController(core, GameDir(), launcher: launcher);
        Assert.True(controller.PageLocked);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.CheckingUpdate);
        Assert.True(controller.PageLocked);
        gate.Set();
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.False(controller.PageLocked);

        // Requested, verifying and signing in all stay unlocked, or the page drops request_submit.
        var attempt = controller.BeginLogin();
        Assert.NotEqual(0, attempt);
        Assert.False(controller.PageLocked);
        var login = controller.SubmitLoginAsync(attempt, new LoginRequest("65", "70", "1", "t"));
        await login;
        Assert.Equal(LaunchPhase.GameRunning, controller.Phase);
        Assert.True(controller.PageLocked);
        launcher.Exit.SetResult(0);
        await WaitFor(() => _finished == 1);
    }

    [Fact]
    public async Task AnswersToAnEarlierAttemptAreStale()
    {
        var core = new FakeCore { LoginGate = new ManualResetEventSlim(false) };
        var controller = MakeController(core, GameDir());
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        // First press ends with submit_error (say reCAPTCHA failed); the second press gets a new id.
        var first = controller.BeginLogin();
        controller.CancelLogin(first);
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        var second = controller.BeginLogin();
        Assert.NotEqual(first, second);
        Assert.False(controller.IsCurrentAttempt(first));
        Assert.True(controller.IsCurrentAttempt(second));

        // A late answer to the first attempt neither ends nor submits the second.
        controller.CancelLogin(first);
        Assert.Equal(LaunchPhase.LoggingIn, controller.Phase);
        Assert.False((await controller.SubmitLoginAsync(first, new LoginRequest("65", "70", "1", "t"))).Ok);
        Assert.DoesNotContain("login_succeeded", core.IntentTypes);

        // Once submit_login arrived the attempt is answered: a duplicate answer is stale too.
        var signIn = controller.SubmitLoginAsync(second, new LoginRequest("65", "70", "1", "t"));
        Assert.False(controller.IsCurrentAttempt(second));
        controller.CancelLogin(second);
        Assert.Equal(LaunchPhase.LoggingIn, controller.Phase);
        core.LoginGate.Set();
        Assert.True((await signIn).Ok);
        await WaitFor(() => _finished == 1);
    }

    [Fact]
    public async Task AFreshPageCancelsARequestedLogin()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir());
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var attempt = controller.BeginLogin();
        Assert.NotEqual(0, attempt);
        controller.AbandonLogin();
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        Assert.False(controller.PageLocked);
        var late = await controller.SubmitLoginAsync(attempt, new LoginRequest("65", "70", "1", "t"));
        Assert.False(late.Ok);
        Assert.DoesNotContain("login_succeeded", core.IntentTypes);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task AFreshPageDropsTheResultOfASignInUnderWay(bool throwOnLogin)
    {
        var core = new FakeCore { LoginGate = new ManualResetEventSlim(false), ThrowOnLogin = throwOnLogin };
        var launcher = new FakeLauncher();
        var controller = MakeController(core, GameDir(), launcher: launcher);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var signIn = Login(controller);
        controller.AbandonLogin();
        Assert.Equal(LaunchPhase.Ready, controller.Phase);

        // The new page logs in too, while the old sign-in is still waiting on the core.
        var attempt = controller.BeginLogin();
        Assert.NotEqual(0, attempt);
        core.LoginGate.Set();
        Assert.Equal((false, "登入已取消"), await signIn);
        Assert.Equal(LaunchPhase.LoggingIn, controller.Phase);
        Assert.Null(launcher.LastLaunch);
        Assert.DoesNotContain("login_succeeded", core.IntentTypes);

        core.ThrowOnLogin = false;
        Assert.True((await controller.SubmitLoginAsync(attempt, new LoginRequest("65", "70", "1", "t"))).Ok);
        await WaitFor(() => _finished == 1);
        Assert.Single(core.Intents, i => (string?)i["type"] == "login_succeeded");
    }

    [Fact]
    public async Task AFreshPageLeavesAnAcceptedLoginLaunching()
    {
        var core = new FakeCore();
        var launcher = new FakeLauncher(exitAtOnce: false);
        var controller = MakeController(core, GameDir(), launcher: launcher);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        Assert.True((await Login(controller)).Ok);
        controller.AbandonLogin();
        Assert.Equal(LaunchPhase.GameRunning, controller.Phase);
        launcher.Exit.SetResult(0);
        await WaitFor(() => _finished == 1);
    }

    [Fact]
    public async Task AGonePageDropsItsSignInBeforeTheNextReady()
    {
        var core = new FakeCore { LoginGate = new ManualResetEventSlim(false) };
        var launcher = new FakeLauncher();
        var controller = MakeController(core, GameDir(), launcher: launcher);
        var page = new PageGate(controller);
        page.Fresh();
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var attempt = controller.BeginLogin();
        Assert.True(page.Accepts("submit_login", attempt));
        var generation = page.Generation;
        var signIn = controller.SubmitLoginAsync(attempt, new LoginRequest("65", "70", "1", "t"));

        // The page navigates away or its process dies; the core answers before any new ready.
        page.Gone();
        Assert.NotEqual(generation, page.Generation);
        core.LoginGate.Set();
        var (ok, message) = await signIn;
        Assert.Equal((false, "登入已取消"), (ok, message?.Shown));
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        Assert.Null(launcher.LastLaunch);
        Assert.DoesNotContain("login_succeeded", core.IntentTypes);

        Assert.False(page.Accepts("submit_login", attempt));
        page.Fresh();
        Assert.False(page.Accepts("submit_login", attempt));
        Assert.False(page.Accepts("submit_error", attempt));
    }

    [Theory]
    [InlineData("ready", true)]
    [InlineData("size", true)]
    [InlineData("validity", false)]
    [InlineData("submit_intent", false)]
    [InlineData("open_url", false)]
    public void APageThatIsNotReadyStillSizesTheLoginView(string type, bool accepted)
    {
        var page = new PageGate(MakeController(new FakeCore(), GameDir()));
        Assert.Equal(accepted, page.Accepts(type, 0));
        page.Fresh();
        Assert.True(page.Accepts(type, 0));
        page.Gone();
        Assert.Equal(accepted, page.Accepts(type, 0));
    }

    [Fact]
    public void LaunchIsPressableOnceTheSecurityCheckHasLoaded()
    {
        var page = new PageGate(MakeController(new FakeCore(), GameDir()));
        // Still loading: the page has not said ready.
        Assert.False(page.CanLaunch);
        Assert.False(page.RecaptchaLoaded);

        page.Fresh(recaptchaLoaded: false);
        Assert.False(page.CanLaunch);
        page.Fresh(recaptchaLoaded: true);
        Assert.True(page.CanLaunch);

        page.Gone();
        Assert.False(page.CanLaunch);
        Assert.False(page.RecaptchaLoaded);
    }

    [Fact]
    public async Task ATypedGameFolderIsCheckedBeforeLogin()
    {
        var core = new FakeCore();
        var controller = MakeController(core, Path.Combine(_root, "empty"));
        controller.Start([]);
        await WaitFor(() => controller.Phase is LaunchPhase.AwaitingInstall or LaunchPhase.Ready or LaunchPhase.Failed);
        var checks = core.PatchCalls.Count;

        Assert.True(controller.ChangeGameDir(GameDir()));
        await WaitFor(() => controller.Phase == LaunchPhase.Ready && core.PatchCalls.Count > checks);
    }

    [Fact]
    public async Task ALoginThePageNeverStartsVerifyingTimesOutSoon()
    {
        var core = new FakeCore();
        var launcher = new FakeLauncher();
        var controller = MakeController(core, GameDir(), launcher: launcher);
        controller.SubmitTimeout = TimeSpan.FromMilliseconds(100);
        var timedOut = 0;
        controller.LoginTimedOut += () => Interlocked.Increment(ref timedOut);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var attempt = controller.BeginLogin();
        Assert.False(controller.CanChangeSettings);
        // A verifying for another attempt does not extend this one.
        controller.Verifying(attempt + 1);
        // The expiry sets Ready before it raises the event, on another thread here; wait for the event.
        await WaitFor(() => Volatile.Read(ref timedOut) == 1);
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        Assert.True(controller.CanChangeSettings);
        Assert.False(controller.IsCurrentAttempt(attempt));

        var late = await controller.SubmitLoginAsync(attempt, new LoginRequest("65", "70", "1", "t"));
        Assert.False(late.Ok);
        Assert.Null(launcher.LastLaunch);
    }

    [Fact]
    public async Task VerifyingGetsTheLongerTimeout()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir());
        controller.SubmitTimeout = TimeSpan.FromMilliseconds(50);
        controller.VerifyTimeout = TimeSpan.FromMilliseconds(600);
        var timedOut = 0;
        controller.LoginTimedOut += () => Interlocked.Increment(ref timedOut);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var attempt = controller.BeginLogin();
        controller.Verifying(attempt);
        // reCAPTCHA (an image challenge, say) outlasts the submit timeout without ending the attempt.
        await Task.Delay(250);
        Assert.Equal(LaunchPhase.LoggingIn, controller.Phase);
        Assert.True(controller.IsCurrentAttempt(attempt));
        Assert.Equal(0, timedOut);

        await WaitFor(() => Volatile.Read(ref timedOut) == 1);
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        Assert.Equal("安全驗證逾時，請再試一次", LaunchController.LoginTimeoutMessage.Shown);
    }

    [Fact]
    public async Task ASignInUnderWayIsNotTimedOutByTheHost()
    {
        var core = new FakeCore { LoginGate = new ManualResetEventSlim(false) };
        var controller = MakeController(core, GameDir());
        controller.SubmitTimeout = TimeSpan.FromMilliseconds(50);
        controller.VerifyTimeout = TimeSpan.FromMilliseconds(50);
        var timedOut = 0;
        controller.LoginTimedOut += () => Interlocked.Increment(ref timedOut);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var attempt = controller.BeginLogin();
        controller.Verifying(attempt);
        var signIn = controller.SubmitLoginAsync(attempt, new LoginRequest("65", "70", "1", "t"));
        await Task.Delay(200);
        Assert.Equal(LaunchPhase.LoggingIn, controller.Phase);
        Assert.Equal(0, timedOut);
        core.LoginGate.Set();
        Assert.True((await signIn).Ok);
        await WaitFor(() => _finished == 1);
    }

    [Fact]
    public async Task TheGameIsMarkedStartingOnlyBetweenLoginAndLaunch()
    {
        var core = new FakeCore { PrepareGate = new ManualResetEventSlim(false) };
        var controller = MakeController(core, GameDir(), launcher: new FakeLauncher(exitAtOnce: false));
        var renders = 0;
        controller.Changed += () => renders++;
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        Assert.False(controller.LaunchingGame);

        var signIn = Login(controller);
        await WaitFor(() => core.IntentTypes.Contains("login_succeeded"));
        Assert.True(controller.LaunchingGame);
        Assert.Equal(LaunchPhase.LoggingIn, controller.Phase);
        var before = renders;

        core.PrepareGate.Set();
        Assert.True((await signIn).Ok);
        Assert.False(controller.LaunchingGame);
        Assert.True(renders > before);
    }

    [Fact]
    public async Task AGonePageLeavesAGameThatIsStillStarting()
    {
        var core = new FakeCore { PrepareGate = new ManualResetEventSlim(false) };
        var launcher = new FakeLauncher(exitAtOnce: false);
        var controller = MakeController(core, GameDir(), launcher: launcher);
        var page = new PageGate(controller);
        page.Fresh();
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var signIn = Login(controller);
        await WaitFor(() => core.IntentTypes.Contains("login_succeeded"));
        // The core accepted the login and the game is being prepared when the page goes.
        page.Gone();
        page.Fresh();
        Assert.Equal(LaunchPhase.LoggingIn, controller.Phase);
        Assert.False(controller.CanChangeSettings);
        Assert.Equal(0, controller.BeginLogin());

        core.PrepareGate.Set();
        Assert.True((await signIn).Ok);
        Assert.Equal(LaunchPhase.GameRunning, controller.Phase);
        launcher.Exit.SetResult(0);
        await WaitFor(() => _finished == 1);
    }

    [Fact]
    public async Task AFolderThatCannotBeSavedIsNotUsed()
    {
        var core = new FakeCore();
        var settings = new MemorySettings();
        var syncDir = Path.Combine(_root, "sync");
        var controller = MakeController(core, GameDir(), syncDir, settings: settings);
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
        var (gameDir, checks, syncs) = (controller.GameDir, core.PatchCalls.Count, core.SyncCalls.Count);

        settings.FailWrites = true;
        Assert.False(controller.ChangeGameDir(Path.Combine(_root, "elsewhere")));
        Assert.False(controller.ChangeSyncDir(Path.Combine(_root, "other-sync")));
        Assert.Equal(gameDir, controller.GameDir);
        Assert.Equal(syncDir, controller.SyncDir);
        Assert.NotNull(controller.SettingsError);
        await Task.Delay(100);
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        Assert.Equal(checks, core.PatchCalls.Count);
        Assert.Equal(syncs, core.SyncCalls.Count);

        settings.FailWrites = false;
        Assert.True(controller.ChangeSyncDir(Path.Combine(_root, "other-sync")));
        Assert.Null(controller.SettingsError);
    }

    [Fact]
    public async Task CancelledLoginDropsALateSubmit()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir());
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var attempt = controller.BeginLogin();
        Assert.NotEqual(0, attempt);
        controller.CancelLogin(attempt);
        Assert.Equal(LaunchPhase.Ready, controller.Phase);
        var late = await controller.SubmitLoginAsync(attempt, new LoginRequest("65", "70", "1", "t"));
        Assert.False(late.Ok);
        Assert.DoesNotContain("submit_login", core.IntentTypes);
    }

    [Fact]
    public async Task ChangingTheSyncFolderKeepsTheInstallOffer()
    {
        var core = new FakeCore
        {
            CheckReplies =
                ["""{"ok":true,"result":{"state":"empty","needs_patch":true,"installed":{},"patches":[],"total_bytes":100,"installed_bytes":200}}"""],
        };
        var controller = MakeController(core, GameDir());
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.AwaitingInstall);

        Assert.True(controller.ChangeSyncDir("/sync"));
        Assert.Equal(LaunchPhase.AwaitingInstall, controller.Phase);
        Assert.Equal("/sync", controller.SyncDir);
        Assert.Empty(core.SyncCalls);
    }

    [Fact]
    public async Task ChangingTheSyncFolderAtLoginPullsRightAway()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir());
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        Assert.True(controller.ChangeSyncDir("/sync"));
        await WaitFor(() => core.SyncCalls.Count == 1 && controller.Phase == LaunchPhase.Ready);
        Assert.Equal(["pull"], core.SyncCalls);
    }

    [Fact]
    public async Task LaunchFailureReportsAndAllowsRetry()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir(), launcher: new FakeLauncher { Throws = true });
        controller.Start([]);
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);

        var result = await Login(controller);
        Assert.Equal((false, "啟動遊戲失敗：spawn failed"), result);
        Assert.Equal(LaunchPhase.Failed, controller.Phase);
        Assert.Contains(core.Intents, i => (string?)i["type"] == "fail" && (string?)i["kind"] == "runtime");
        controller.Retry();
        await WaitFor(() => controller.Phase == LaunchPhase.Ready);
    }

    [Fact]
    public void OpensOnlyHttpsLinks()
    {
        Assert.Equal("https://policies.google.com/privacy", Feeds.ExternalUri("https://policies.google.com/privacy")?.AbsoluteUri);
        Assert.Null(Feeds.ExternalUri("http://example.com/"));
        Assert.Null(Feeds.ExternalUri("javascript:alert(1)"));
        Assert.Null(Feeds.ExternalUri("file:///C:/Windows/System32/calc.exe"));
        Assert.Null(Feeds.ExternalUri("/relative"));
        Assert.Null(Feeds.ExternalUri(null));
    }

    [Fact]
    public void WorldListAgeIsBlankUntilAListLoads()
    {
        var now = new DateTime(2026, 12, 17, 12, 0, 0);
        Assert.Equal("", Feeds.UpdatedText(default, now));
        Assert.Equal("剛剛更新", Feeds.UpdatedText(now.AddSeconds(-30), now));
        Assert.Equal("5 分鐘前更新", Feeds.UpdatedText(now.AddMinutes(-5), now));
        Assert.Equal("2 小時前更新", Feeds.UpdatedText(now.AddHours(-2), now));
    }

    [Fact]
    public async Task FeedsParseAndHideWhenTheyFail()
    {
        var core = new FakeCore();
        var controller = MakeController(core, GameDir());

        var worlds = await controller.FetchWorldsAsync();
        Assert.Equal([new WorldStatus("伊弗利特", 1, true), new WorldStatus("鳳凰", 0, false)], worlds);
        Assert.Null(await controller.FetchNewsAsync());
        var links = await controller.FetchLinksAsync();
        Assert.Equal(new[] { "member", "news" }, links!.Keys.Order().ToArray());
    }

    [Fact]
    public async Task ResolveRequestKeepsFilePathsVerbatim()
    {
        var core = new FakeCore { PullReply = ConflictReply };
        var controller = MakeController(core, GameDir(), syncDir: "/s");
        controller.Start(["--profile", "raider"]);
        await WaitFor(() => controller.Phase == LaunchPhase.Conflict);

        controller.Resolve(new Dictionary<string, SyncSide> { ["FFXIV_CHR01/HOTBAR.DAT"] = SyncSide.Local });
        await WaitFor(() => core.LastResolve is not null);
        Assert.Equal("""{"FFXIV_CHR01/HOTBAR.DAT":"local"}""", core.LastResolve!["choices"]!.ToJsonString());
        Assert.Equal(Path.Combine(DataDir, "sync", "raider.json"), (string?)core.LastResolve["state_file"]);
        Assert.Equal("raider", (string?)core.LastResolve["profile"]);
        Assert.Equal("/s", (string?)core.LastResolve["store"]);
    }
}

/// <summary>Each reading is one step after the last, so a game run lasts one step.</summary>
internal sealed class StepClock(TimeSpan step) : TimeProvider
{
    private DateTimeOffset _now = new(2026, 12, 17, 12, 0, 0, TimeSpan.Zero);

    public override DateTimeOffset GetUtcNow() => _now += step;
}
