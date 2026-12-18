namespace Aetheryte.Windows;

/// <summary>Where the launcher keeps its data and the synced profile settings.</summary>
internal sealed record AppPaths(string Data, string Profiles, bool Portable = false)
{
    /// <summary>A data folder beside Aetheryte.exe makes the copy portable and holds its data.</summary>
    public static AppPaths For(string appDir, string localAppData, string userProfile)
    {
        var data = Path.Combine(appDir, "data");
        if (Directory.Exists(data))
        {
            return new(data, Path.Combine(data, "profiles"), Portable: true);
        }
        return new(Path.Combine(localAppData, "Aetheryte"), Path.Combine(userProfile, ".aetheryte", "profiles"));
    }

    public static AppPaths Current { get; } = For(
        AppContext.BaseDirectory,
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile));
}
