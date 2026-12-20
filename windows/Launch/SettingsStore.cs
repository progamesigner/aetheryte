using System.Text;
using System.Text.Json.Nodes;

namespace Aetheryte.Windows;

/// <summary>Where the launcher keeps its settings; tests pass one that never touches the disk.</summary>
internal interface ISettingsStore
{
    /// <summary>A copy of the value; changing it changes nothing until <see cref="SetNode"/>.</summary>
    JsonNode? GetNode(string key);

    /// <summary>False when the value could not be saved; the store then keeps the old one.</summary>
    bool SetNode(string key, JsonNode? value);
}

internal static class SettingsStoreStrings
{
    public static string? GetString(this ISettingsStore store, string key) =>
        store.GetNode(key) is JsonValue value && value.TryGetValue<string>(out var text) ? text : null;

    public static bool SetString(this ISettingsStore store, string key, string? value) =>
        store.SetNode(key, value is null ? null : JsonValue.Create(value));
}

/// <summary>A JSON object, written whole on every change.</summary>
internal sealed class JsonFileSettingsStore : ISettingsStore
{
    private readonly string _path;
    private JsonObject _values = [];

    public JsonFileSettingsStore(string path)
    {
        _path = path;
        try
        {
            if (!File.Exists(path)) return;
            if (JsonNode.Parse(File.ReadAllText(path, Encoding.UTF8)) is JsonObject values) _values = values;
        }
        catch
        {
            // A corrupt file starts over; the user can pick the folders again.
        }
    }

    public JsonNode? GetNode(string key) => _values[key]?.DeepClone();

    public bool SetNode(string key, JsonNode? value)
    {
        var old = _values[key]?.DeepClone();
        var had = _values.ContainsKey(key);
        if (value is null) _values.Remove(key);
        else _values[key] = value.DeepClone();
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
            File.WriteAllText(_path, _values.ToJsonString(), new UTF8Encoding(false));
            return true;
        }
        catch
        {
            if (had) _values[key] = old;
            else _values.Remove(key);
            return false;
        }
    }
}

/// <summary>
/// One region's settings, kept under <c>regions.&lt;code&gt;</c> of the launcher-wide store. Before 0.4.0
/// Taiwan's sat at the top; <see cref="MoveLegacy"/> moves them once.
/// </summary>
internal sealed class RegionSettings(ISettingsStore root, string region) : ISettingsStore
{
    public const string Taiwan = "tw";
    private const string RegionsKey = "regions";
    private static readonly string[] LegacyKeys =
        [LaunchController.GameDirKey, LaunchController.SyncDirKey, LaunchController.ProfileKey, LaunchController.DefaultUserDirKey];

    public JsonNode? GetNode(string key) => (root.GetNode(RegionsKey) as JsonObject)?[region]?[key]?.DeepClone();

    public bool SetNode(string key, JsonNode? value)
    {
        var regions = root.GetNode(RegionsKey) as JsonObject ?? [];
        if (regions[region] is not JsonObject mine)
        {
            mine = [];
            regions[region] = mine;
        }
        if (value is null) mine.Remove(key);
        else mine[key] = value.DeepClone();
        return root.SetNode(RegionsKey, regions);
    }

    /// <summary>Moves pre-0.4.0 top-level settings under Taiwan unless Taiwan already has its own.</summary>
    public static void MoveLegacy(ISettingsStore root)
    {
        var regions = root.GetNode(RegionsKey) as JsonObject ?? [];
        var legacy = new JsonObject();
        foreach (var key in LegacyKeys)
        {
            if (root.GetString(key) is { } value) legacy[key] = value;
        }
        if (legacy.Count == 0) return;
        if (regions[Taiwan] is null)
        {
            regions[Taiwan] = legacy;
            if (!root.SetNode(RegionsKey, regions)) return;
        }
        foreach (var key in LegacyKeys) root.SetNode(key, null);
    }
}
