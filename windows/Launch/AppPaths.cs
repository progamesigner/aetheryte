namespace Aetheryte.Windows;

/// <summary>Where the launcher keeps its data and the synced profile settings.</summary>
internal sealed record AppPaths(string Data, string Profiles)
{
    /// <summary>A file beside Aetheryte.exe that turns the copy into a portable one.</summary>
    public const string PortableMarker = "portable";

    public static AppPaths For(string appDir, string localAppData, string userProfile)
    {
        if (File.Exists(Path.Combine(appDir, PortableMarker)))
        {
            var data = Path.Combine(appDir, "data");
            return new(data, Path.Combine(data, "profiles"));
        }
        return new(Path.Combine(localAppData, "Aetheryte"), Path.Combine(userProfile, ".aetheryte", "profiles"));
    }

    public static AppPaths Current { get; } = For(
        AppContext.BaseDirectory,
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile));
}
