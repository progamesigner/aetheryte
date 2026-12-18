using Xunit;

namespace Aetheryte.Windows.Tests;

public sealed class VersionLineTests
{
    private static string? Line(
        LaunchPhase phase, bool session = false, string? version = "7.2", string? target = null) =>
        VersionLine.For(phase, session, launchingGame: false, signingIn: false, pageReady: true, version, target);

    [Fact]
    public void TheVersionShowsOutsideAGameSession()
    {
        Assert.Equal("遊戲 7.2 · 已是最新", Line(LaunchPhase.Ready));
        Assert.Equal("遊戲 7.2 · 已是最新", Line(LaunchPhase.Failed));
        Assert.Equal("遊戲 7.2 → 7.25", Line(LaunchPhase.Patching, target: "7.25"));
    }

    [Theory]
    [InlineData(nameof(LaunchPhase.GameRunning))]
    [InlineData(nameof(LaunchPhase.Syncing))]
    [InlineData(nameof(LaunchPhase.Failed))]
    [InlineData(nameof(LaunchPhase.Conflict))]
    public void TheVersionHidesWhileTheGameRunsAndItsSettingsSync(string phase) =>
        Assert.Null(Line(Enum.Parse<LaunchPhase>(phase), session: true));

    [Fact]
    public void ProgressStillReplacesTheVersionWhileLaunching()
    {
        Assert.Equal("正在啟動遊戲…", VersionLine.For(LaunchPhase.LoggingIn, false, true, false, true, "7.2", null));
        Assert.Equal("登入伺服器…", VersionLine.For(LaunchPhase.LoggingIn, false, false, true, true, "7.2", null));
        Assert.Equal("安全驗證…", VersionLine.For(LaunchPhase.LoggingIn, false, false, false, true, "7.2", null));
        Assert.Equal("正在載入安全驗證…", VersionLine.For(LaunchPhase.Ready, false, false, false, false, "7.2", null));
    }
}
