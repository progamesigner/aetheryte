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

    private static UpdateModel Model(FakeUpdateCore core, FakeRunner runner, bool portable = false) =>
        new(core, runner, "windows-x64", Path.Combine(Path.GetTempPath(), "aetheryte-update-tests"), "0.2.0", portable);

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
        }
    }

    [Fact]
    public async Task AReleaseDownloadsTheBuildsInstallerAndWaitsForARestart()
    {
        var core = new FakeUpdateCore { CheckReply = Found };
        var runner = new FakeRunner();
        var updates = Model(core, runner);
        await updates.CheckAsync();
        Assert.Equal(UpdateStage.Available, updates.Stage);
        Assert.Equal("0.3.0", updates.Info!.Version);
        Assert.Equal(["新功能", "修正"], updates.Info.Highlights);
        Assert.Equal(19000000, updates.Info.Size);

        await updates.DownloadAsync();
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
