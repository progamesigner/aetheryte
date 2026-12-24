using System.Text;
using System.Text.Json;

namespace Aetheryte.Windows;

/// <summary>A language the interface can use; the name is in the language itself.</summary>
internal sealed record Language(string Tag, string Name);

/// <summary>Something to tell the player, kept as a key so that it follows a change of language.</summary>
internal sealed class Message
{
    private readonly string _text;
    /// <summary>Null when the text is shown as it is: a name, a number or what a server said.</summary>
    private readonly (string Name, Message Value)[]? _values;

    private Message(string text, (string Name, Message Value)[]? values) => (_text, _values) = (text, values);

    public static Message Key(string key, params (string Name, Message Value)[] values) => new(key, values);

    public static implicit operator Message(string text) => new(text, null);

    /// <summary>The core's error: a text, or <c>{"key","args"}</c>; null when there is none.</summary>
    public static Message? Read(JsonElement element)
    {
        if (element.ValueKind == JsonValueKind.String) return element.GetString()!;
        if (Json.String(element, "key") is not { } key) return null;
        var values = element.TryGetProperty("args", out var args) && args.ValueKind == JsonValueKind.Object
            ? args.EnumerateObject().Select(arg => (arg.Name, Read(arg.Value) ?? "")).ToArray()
            : [];
        return new Message(key, values);
    }

    /// <summary>In the language in use now; an unknown key shows itself.</summary>
    public string Shown
    {
        get
        {
            if (_values is null) return _text;
            var text = Words.Find(_text);
            var shown = new StringBuilder();
            var at = 0;
            // Filled in once, so a value that holds braces stays as it is.
            while (text.IndexOf('{', at) is var open and >= 0 && text.IndexOf('}', open) is var close and >= 0)
            {
                var name = text[(open + 1)..close];
                var value = _values.FirstOrDefault(v => v.Name == name).Value;
                shown.Append(text, at, open - at).Append(value?.Shown ?? $"{{{name}}}");
                at = close + 1;
            }
            return shown.Append(text, at, text.Length - at).ToString();
        }
    }
}

/// <summary>The interface's words from the core; the window draws them again on <see cref="Changed"/>.</summary>
internal static class Words
{
    public const string Key = "language";

    private static Dictionary<string, string> s_texts = [];
    private static ISettingsStore? s_settings;
    private static Func<string, string> s_core = _ => "{}";
    private static string s_system = "";

    /// <summary>The language in use, as a tag.</summary>
    public static string Language { get; private set; } = "";
    public static IReadOnlyList<Language> Languages { get; private set; } = [];
    /// <summary>The player's choice; empty follows the system.</summary>
    public static string Saved { get; private set; } = "";

    public static event Action? Changed;

    /// <summary>Takes the saved choice; called before the first word is needed.</summary>
    public static void Start(ISettingsStore settings, Func<string, string> core, string system)
    {
        (s_settings, s_core, s_system) = (settings, core, system);
        Saved = settings.GetString(Key) ?? "";
        Load();
    }

    /// <summary>Applies at once.</summary>
    public static void Pick(string tag)
    {
        Saved = tag;
        s_settings?.SetString(Key, tag.Length == 0 ? null : tag);
        Load();
        Changed?.Invoke();
    }

    /// <summary>The text of a key in the language in use, with its values filled in.</summary>
    public static string T(string key, params (string Name, string Value)[] values) =>
        Message.Key(key, [.. values.Select(v => (v.Name, (Message)v.Value))]).Shown;

    /// <summary>Two sentences in a row; only languages that end them with "." need a space between.</summary>
    public static string Sentences(string first, string second) => first + (first.EndsWith('.') ? " " : "") + second;

    internal static string Find(string key) => s_texts.GetValueOrDefault(key, key);

    private static void Load()
    {
        using var doc = JsonDocument.Parse(s_core(Json.Object(w =>
        {
            w.WriteString("saved", Saved);
            w.WriteString("system", s_system);
            w.WriteString("platform", "win");
        })));
        var reply = doc.RootElement.GetProperty("result");
        Language = reply.GetProperty("language").GetString()!;
        s_texts = reply.GetProperty("texts").EnumerateObject().ToDictionary(t => t.Name, t => t.Value.GetString()!);
        Languages = [.. reply.GetProperty("languages").EnumerateArray()
            .Select(l => new Language(l.GetProperty("tag").GetString()!, l.GetProperty("name").GetString()!))];
    }
}
