using Xunit;

namespace Aetheryte.Windows.Tests;

public sealed class DialogGateTests
{
    [Fact]
    public async Task ASecondDialogIsIgnoredWhileOneIsOpen()
    {
        var gate = new DialogGate();
        var first = new TaskCompletionSource<int>();
        var shown = 0;

        var open = gate.ShowAsync(() => { shown++; return first.Task; });
        Assert.True(gate.IsOpen);
        Assert.Null(await gate.ShowAsync(() => { shown++; return Task.FromResult(2); }));
        Assert.Equal(1, shown);

        first.SetResult(1);
        Assert.Equal(1, await open);
        Assert.False(gate.IsOpen);
        Assert.Equal(3, await gate.ShowAsync(() => Task.FromResult(3)));
    }

    [Fact]
    public async Task AFailedDialogStillLetsTheNextOneShow()
    {
        var gate = new DialogGate();
        await Assert.ThrowsAsync<InvalidOperationException>(
            () => gate.ShowAsync<int>(() => throw new InvalidOperationException()));
        Assert.False(gate.IsOpen);
        Assert.Equal(4, await gate.ShowAsync(() => Task.FromResult(4)));
    }
}
