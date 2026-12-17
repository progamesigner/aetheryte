using System.Buffers;
using System.Text;
using System.Text.Json;

namespace Aetheryte.Windows;

/// <summary>Where the launcher keeps its settings; tests pass one that never touches the disk.</summary>
internal interface ISettingsStore
{
    string? GetString(string key);
    /// <summary>False when the value could not be saved; the store then keeps the old one.</summary>
    bool SetString(string key, string? value);
}

/// <summary>A flat JSON object of strings, written whole on every change.</summary>
internal sealed class JsonFileSettingsStore : ISettingsStore
{
    private readonly string _path;
    private readonly Dictionary<string, string> _values = [];

    public JsonFileSettingsStore(string path)
    {
        _path = path;
        try
        {
            if (!File.Exists(path)) return;
            using var doc = JsonDocument.Parse(File.ReadAllText(path, Encoding.UTF8));
            foreach (var property in doc.RootElement.EnumerateObject())
            {
                if (property.Value.ValueKind == JsonValueKind.String) _values[property.Name] = property.Value.GetString()!;
            }
        }
        catch
        {
            // A corrupt file starts over; the user can pick the folders again.
        }
    }

    public string? GetString(string key) => _values.TryGetValue(key, out var value) ? value : null;

    public bool SetString(string key, string? value)
    {
        var had = _values.TryGetValue(key, out var old);
        if (value is null) _values.Remove(key);
        else _values[key] = value;
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
            var buffer = new ArrayBufferWriter<byte>();
            using (var w = new Utf8JsonWriter(buffer))
            {
                w.WriteStartObject();
                foreach (var (name, text) in _values) w.WriteString(name, text);
                w.WriteEndObject();
            }
            File.WriteAllBytes(_path, buffer.WrittenSpan.ToArray());
            return true;
        }
        catch
        {
            if (had) _values[key] = old!;
            else _values.Remove(key);
            return false;
        }
    }
}
