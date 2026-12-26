using Xunit;

namespace Aetheryte.Windows.Tests;

public sealed class UpdateModelTests
{
    private const string Found = """
        {"ok":true,"result":{"version":"0.3.0","notes_url":"https://example.com/v0.3.0",
         "notes":{"en":["New"],"zh-TW":["新功能","修正"]},
         "file":{"urls":["https://example.com/setup.exe"],"size":19000000,"sha256":"ab"}}}
        """;

    private sealed class FakeUpdateCore : IUpdateCore
    {
        public string CheckReply { get; set; } = """{"ok":true,"result":null}""";
        public string DownloadReply { get; set; } = """{"ok":true}""";
        public List<string> Checks { get; } = [];
        public List<string> Downloads { get; } = [];

        public string UpdateCheckJson(string requestJson)
        {
            Checks.Add(requestJson);
            return CheckReply;
        }

        public string UpdateDownloadJson(string requestJson, Action<string> onProgress)
        {
            Downloads.Add(requestJson);
            onProgress("""{"downloaded":9500000,"total":19000000}""");
            return DownloadReply;
        }
    }

    private sealed class FakeRunner : IInstallerRunner
    {
        public List<(string Setup, bool Relaunch)> Runs { get; } = [];
        public void Run(string setupPath, bool relaunch) => Runs.Add((setupPath, relaunch));
    }

    // 2026-12-20 14:32 in Taipei.
    private static readonly DateTimeOffset Now = new(2026, 12, 20, 6, 32, 0, TimeSpan.Zero);
    private static readonly TimeZoneInfo Taipei = TimeZoneInfo.CreateCustomTimeZone("Taipei", TimeSpan.FromHours(8), "Taipei", "Taipei");

    private static UpdateModel Model(
        FakeUpdateCore core, FakeRunner runner, bool portable = false, ISettingsStore? settings = null, DateTimeOffset? now = null) =>
        new(core, runner, settings ?? new MemorySettings(), "windows-x64",
            Path.Combine(Path.GetTempPath(), "aetheryte-update-tests"), "0.2.0", portable, () => now ?? Now);

    private static UpdateStatusText Status(UpdateModel updates) => UpdateStatus.Describe(updates, Now, Taipei);

    [Fact]
    public async Task NoReleaseKeepsThePillHidden()
    {
        var core = new FakeUpdateCore();
        var updates = Model(core, new FakeRunner());
        await updates.CheckAsync();
        Assert.Equal(UpdateStage.None, updates.Stage);
        Assert.Contains("\"file\":\"windows-x64\"", core.Checks.Single());
    }

    [Fact]
    public async Task AFailedCheckStaysSilent()
    {
        foreach (var reply in new[] { """{"ok":false,"error":"offline"}""", "not json", """{"ok":true,"result":{}}""" })
        {
            var updates = Model(new FakeUpdateCore { CheckReply = reply }, new FakeRunner());
            await updates.CheckAsync();
            Assert.Equal(UpdateStage.None, updates.Stage);
            Assert.NotNull(updates.CheckFailure);
            Assert.Null(updates.LastChecked);
        }
    }

    [Fact]
    public async Task AGoodCheckIsRememberedAcrossLaunches()
    {
        var settings = new MemorySettings();
        var updates = Model(new FakeUpdateCore(), new FakeRunner(), settings: settings, now: Now.ToOffset(TimeSpan.FromHours(8)));
        var checking = new List<bool>();
        updates.Changed += () => checking.Add(updates.Checking);
        await updates.CheckAsync();
        Assert.Equal([true, false], checking);
        Assert.Equal(Now, updates.LastChecked);
        Assert.Equal("已是最新版本 · 上次檢查：今天 14:32", Status(updates).Line);
        Assert.Equal("2026-12-20T06:32:00.0000000+00:00", settings.GetString("lastUpdateCheck"));

        var relaunched = Model(new FakeUpdateCore(), new FakeRunner(), settings: settings);
        Assert.Equal(Now, relaunched.LastChecked);
        Assert.Equal("已是最新版本 · 上次檢查：今天 14:32", Status(relaunched).Line);
    }

    [Fact]
    public async Task AFailedCheckSaysWhyAndKeepsTheLastGoodOne()
    {
        var settings = new MemorySettings();
        await Model(new FakeUpdateCore(), new FakeRunner(), settings: settings, now: Now.AddDays(-1)).CheckAsync();
        var core = new FakeUpdateCore { CheckReply = """{"ok":false,"error":"network error: offline","kind":"network"}""" };
        var updates = Model(core, new FakeRunner(), settings: settings);
        await updates.CheckAsync();
        Assert.Equal("network", updates.CheckFailure);
        var status = Status(updates);
        Assert.Equal("無法連線到更新伺服器 · 上次嘗試：今天 14:32", status.Line);
        Assert.Equal("上次成功檢查：昨天 14:32", status.Detail);
        Assert.True(status.ActionEnabled);

        core.CheckReply = """{"ok":true,"result":null}""";
        await updates.CheckAsync();
        Assert.Null(updates.CheckFailure);
        Assert.Null(Status(updates).Detail);
    }

    [Fact]
    public async Task ABuildWithoutKeysCannotCheck()
    {
        var core = new FakeUpdateCore { CheckReply = """{"ok":false,"error":"not configured","kind":"not_configured"}""" };
        var updates = Model(core, new FakeRunner());
        await updates.CheckAsync();
        var status = Status(updates);
        Assert.Equal("這個版本沒有內建更新金鑰，不會檢查更新", status.Line);
        Assert.False(status.ActionEnabled);
    }

    [Fact]
    public async Task AFoundReleaseOpensTheUpdateInsteadOfCheckingAgain()
    {
        var core = new FakeUpdateCore { CheckReply = Found };
        var updates = Model(core, new FakeRunner());
        await updates.CheckAsync();
        var status = Status(updates);
        Assert.Equal("有新版本 0.3.0 · 上次檢查：今天 14:32", status.Line);
        Assert.Equal("查看更新", status.Action);
        Assert.True(status.OpensUpdate);
        await updates.CheckAsync();
        Assert.Single(core.Checks);
    }

    [Fact]
    public void TimesReadAsTodayYesterdayOrADate()
    {
        Assert.Equal("今天 00:05", UpdateStatus.TimeLabel(new(2026, 12, 19, 16, 5, 0, TimeSpan.Zero), Now, Taipei));
        Assert.Equal("昨天 23:59", UpdateStatus.TimeLabel(new(2026, 12, 19, 15, 59, 0, TimeSpan.Zero), Now, Taipei));
        Assert.Equal("2026/12/18 22:05", UpdateStatus.TimeLabel(new(2026, 12, 18, 14, 5, 0, TimeSpan.Zero), Now, Taipei));
    }

    [Fact]
    public async Task AReleaseDownloadsTheBuildsInstallerAndWaitsForARestart()
    {
        var core = new FakeUpdateCore { CheckReply = Found };
        var runner = new FakeRunner();
        // Construct off xUnit's context so progress runs inline before the download returns.
        var updates = await Task.Run(() => Model(core, runner));
        await updates.CheckAsync();
        Assert.Equal(UpdateStage.Available, updates.Stage);
        Assert.Equal("0.3.0", updates.Info!.Version);
        Assert.Equal(["新功能", "修正"], updates.Info.Highlights("zh-TW"));
        Assert.Equal(["New"], updates.Info.Highlights("en"));
        Assert.Equal(["New"], updates.Info.Highlights("ja"));
        Assert.Equal(19000000, updates.Info.Size);

        var progress = new List<long>();
        updates.Changed += () =>
        {
            if (updates.Stage == UpdateStage.Downloading) progress.Add(updates.Downloaded);
        };
        await updates.DownloadAsync();
        Assert.Contains(9500000L, progress);
        Assert.Equal(UpdateStage.Ready, updates.Stage);
        Assert.Equal(19000000, updates.Downloaded);
        var request = core.Downloads.Single();
        Assert.Contains("\"urls\":[\"https://example.com/setup.exe\"]", request);
        Assert.Contains("aetheryte-0.3.0-windows-x64.exe", request);
        Assert.Empty(runner.Runs);
    }

    [Fact]
    public async Task AFailedDownloadOffersTheReleaseAgain()
    {
        var core = new FakeUpdateCore { CheckReply = Found, DownloadReply = """{"ok":false,"error":"x"}""" };
        var updates = Model(core, new FakeRunner());
        await updates.CheckAsync();
        await updates.DownloadAsync();
        Assert.Equal(UpdateStage.Available, updates.Stage);
        Assert.NotNull(updates.Failure);
    }

    [Fact]
    public async Task RestartAndQuitRunTheInstallerOnce()
    {
        var core = new FakeUpdateCore { CheckReply = Found };
        var runner = new FakeRunner();
        var updates = Model(core, runner);
        await updates.CheckAsync();
        updates.InstallOnQuit();
        Assert.Empty(runner.Runs);

        await updates.DownloadAsync();
        updates.Restart();
        updates.InstallOnQuit();
        var run = Assert.Single(runner.Runs);
        Assert.True(run.Relaunch);
        Assert.EndsWith("aetheryte-0.3.0-windows-x64.exe", run.Setup);
    }

    [Fact]
    public async Task QuittingInstallsWithoutReopening()
    {
        var runner = new FakeRunner();
        var updates = Model(new FakeUpdateCore { CheckReply = Found }, runner);
        await updates.CheckAsync();
        await updates.DownloadAsync();
        updates.InstallOnQuit();
        Assert.False(Assert.Single(runner.Runs).Relaunch);
    }

    [Fact]
    public async Task APortableCopyNeverDownloadsAnInstaller()
    {
        var core = new FakeUpdateCore { CheckReply = Found };
        var updates = Model(core, new FakeRunner(), portable: true);
        await updates.CheckAsync();
        await updates.DownloadAsync();
        Assert.Equal(UpdateStage.Available, updates.Stage);
        Assert.Empty(core.Downloads);
    }

    [Fact]
    public async Task LaterFoldsThePill()
    {
        var updates = Model(new FakeUpdateCore { CheckReply = Found }, new FakeRunner());
        await updates.CheckAsync();
        var changes = 0;
        updates.Changed += () => changes++;
        updates.Later();
        Assert.True(updates.Collapsed);
        Assert.Equal(1, changes);
    }
}
