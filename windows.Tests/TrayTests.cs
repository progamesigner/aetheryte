using Xunit;

namespace Aetheryte.Windows.Tests;

public sealed class TrayTests
{
    [Fact]
    public void TheToggleFollowsTheWindowAndTheStatusOnlyShowsInASession()
    {
        var idle = TrayMenu.For(status: null, windowShown: true);
        Assert.Null(idle.Status);
        Assert.Equal("隱藏 Aetheryte", idle.ToggleLabel);

        var hidden = TrayMenu.For("遊戲執行中", windowShown: false);
        Assert.Equal("遊戲執行中", hidden.Status);
        Assert.Equal("顯示 Aetheryte", hidden.ToggleLabel);
        Assert.Equal("結束 Aetheryte", TrayMenu.QuitLabel);
    }
}
