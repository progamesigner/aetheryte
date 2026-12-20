namespace Aetheryte.Windows;

/// <summary>Where the launcher keeps its data; <paramref name="Home"/> holds the regions' profile folders.</summary>
internal sealed record AppPaths(string Data, string Home, bool Portable = false)
{
    /// <summary>A data folder beside Aetheryte.exe makes the copy portable and holds its data.</summary>
    public static AppPaths For(string appDir, string localAppData, string userProfile)
    {
        var data = Path.Combine(appDir, "data");
        if (Directory.Exists(data)) return new(data, data, Portable: true);
        return new(Path.Combine(localAppData, "Aetheryte"), Path.Combine(userProfile, ".aetheryte"));
    }

    public static AppPaths Current { get; } = For(
        AppContext.BaseDirectory,
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile));
}

/// <summary>One region's profile, default settings and sync record folders, as the core places them.</summary>
internal sealed record RegionLayout(string Profiles, string DefaultUserDir, string SyncState)
{
    /// <summary>Asks the core, which first moves Taiwan's pre-0.4.0 folders into the region's.</summary>
    public static RegionLayout For(string region, AppPaths paths, Func<string, string> layoutJson)
    {
        var request = Json.Object(w =>
        {
            w.WriteString("region", region);
            w.WriteString("home", paths.Home);
            w.WriteString("data", paths.Data);
        });
        using var doc = System.Text.Json.JsonDocument.Parse(layoutJson(request));
        var result = doc.RootElement.GetProperty("result");
        return new(
            result.GetProperty("profiles").GetString()!,
            result.GetProperty("default_user_dir").GetString()!,
            result.GetProperty("sync_state").GetString()!);
    }
}
