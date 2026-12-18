using Xunit;

namespace Aetheryte.Windows.Tests;

public sealed class AppPathsTests : IDisposable
{
    private readonly string _app = Directory.CreateTempSubdirectory("aetheryte-app").FullName;

    public void Dispose() => Directory.Delete(_app, recursive: true);

    [Fact]
    public void AnInstalledCopyKeepsItsDataInTheUserProfile()
    {
        var paths = AppPaths.For(_app, @"C:\Users\me\AppData\Local", @"C:\Users\me");
        Assert.Equal(Path.Combine(@"C:\Users\me\AppData\Local", "Aetheryte"), paths.Data);
        Assert.Equal(Path.Combine(@"C:\Users\me", ".aetheryte", "profiles"), paths.Profiles);
        Assert.False(paths.Portable);
    }

    [Fact]
    public void APortableCopyKeepsEverythingBesideTheApp()
    {
        Directory.CreateDirectory(Path.Combine(_app, "data"));
        var paths = AppPaths.For(_app, @"C:\Users\me\AppData\Local", @"C:\Users\me");
        Assert.Equal(Path.Combine(_app, "data"), paths.Data);
        Assert.Equal(Path.Combine(_app, "data", "profiles"), paths.Profiles);
        Assert.True(paths.Portable);
    }
}
