using System.Text.Json;

namespace Aetheryte.Windows;

internal sealed record ThemeAccent(string Accent, string OnAccent, string Link);

internal sealed record ThemeSurfaces(
    string Window, string Card, string Field, string Line, string Frame, int FrameWidth, string Text, string Secondary, string Ok);

/// <summary>SVG path data to stroke: the motif is 24 × 24, the scene 320 × 92.</summary>
internal sealed record ThemeArt(string Motif, string Scene);

/// <summary>One theme from the core's catalogue; colours are <c>#RRGGBB</c>, name and description text keys.</summary>
internal sealed record LauncherTheme(
    string Id,
    string Group,
    string Name,
    string Description,
    string? Scheme,
    ThemeSurfaces? Surfaces,
    ThemeAccent? Light,
    ThemeAccent? Dark,
    ThemeArt? Art,
    IReadOnlyList<string> Swatch)
{
    public ThemeAccent? Accent(bool dark) => dark ? Dark : Light;

    /// <summary>The catalogue from the core's reply, the theme that follows the system first.</summary>
    public static IReadOnlyList<LauncherTheme> Parse(string json)
    {
        using var doc = JsonDocument.Parse(json);
        return [.. doc.RootElement.GetProperty("result").EnumerateArray().Select(theme => new LauncherTheme(
            Text(theme, "id"),
            Text(theme, "group"),
            Text(theme, "name"),
            Text(theme, "description"),
            Json.String(theme, "scheme"),
            Part(theme, "surfaces", s => new ThemeSurfaces(
                Text(s, "window"), Text(s, "card"), Text(s, "field"), Text(s, "line"),
                Text(s, "frame"), s.GetProperty("frame_width").GetInt32(), Text(s, "text"), Text(s, "secondary"), Text(s, "ok"))),
            Part(theme, "light", ParseAccent),
            Part(theme, "dark", ParseAccent),
            Part(theme, "art", a => new ThemeArt(Text(a, "motif"), Text(a, "scene"))),
            [.. theme.GetProperty("swatch").EnumerateArray().Select(c => c.GetString() ?? "")]))];
    }

    /// <summary>The theme for a saved id; a missing or unknown one follows the system.</summary>
    public static LauncherTheme Find(IReadOnlyList<LauncherTheme> all, string? id) =>
        all.FirstOrDefault(theme => theme.Id == id) ?? all[0];

    /// <summary>
    /// WinUI's brushes to recolour under a light or dark appearance. A brush not named here keeps
    /// Windows' own colour.
    /// </summary>
    public IReadOnlyDictionary<string, string> Brushes(bool dark)
    {
        var brushes = new Dictionary<string, string>();
        if (Accent(dark) is { } accent)
        {
            foreach (var key in AccentFills) brushes[key] = accent.Accent;
            foreach (var key in AccentTexts) brushes[key] = accent.Link;
            foreach (var key in OnAccentTexts) brushes[key] = accent.OnAccent;
        }
        if (Surfaces is { } surfaces && Scheme == (dark ? "dark" : "light"))
        {
            // WinUI throws when its dark brush is recoloured; the dark themes keep its white text.
            if (!dark) brushes["TextFillColorPrimaryBrush"] = surfaces.Text;
            brushes["TextFillColorSecondaryBrush"] = surfaces.Secondary;
            brushes["TextFillColorTertiaryBrush"] = surfaces.Secondary;
            brushes["LayerFillColorDefaultBrush"] = surfaces.Window;
            brushes["LayerFillColorAltBrush"] = surfaces.Card;
            brushes["SolidBackgroundFillColorBaseBrush"] = surfaces.Window;
            brushes["CardBackgroundFillColorDefaultBrush"] = surfaces.Card;
            brushes["CardStrokeColorDefaultBrush"] = surfaces.Frame;
            brushes["DividerStrokeColorDefaultBrush"] = surfaces.Line;
            brushes["SystemFillColorSuccessBrush"] = surfaces.Ok;
            brushes["WorldOkBrush"] = surfaces.Ok;
        }
        return brushes;
    }

    // Match WinUI's SystemFillColorCritical on the embedded login card.
    public static string ErrorColor(bool dark) => dark ? "#FF99A4" : "#C42B1C";

    // Native light hover and press fills let too much of the card through behind white labels.
    public double? FillOpacity(string key, bool dark) => dark || Light is null ? null : key switch
    {
        "AccentFillColorSecondaryBrush" => 0.97,
        "AccentFillColorTertiaryBrush" => 0.94,
        _ => null,
    };

    public static readonly string[] AccentFills =
        ["AccentFillColorDefaultBrush", "AccentFillColorSecondaryBrush", "AccentFillColorTertiaryBrush"];
    public static readonly string[] AccentTexts =
        ["AccentTextFillColorPrimaryBrush", "AccentTextFillColorSecondaryBrush", "AccentTextFillColorTertiaryBrush"];
    private static readonly string[] OnAccentTexts =
        ["TextOnAccentFillColorPrimaryBrush", "TextOnAccentFillColorSecondaryBrush"];

    private static ThemeAccent ParseAccent(JsonElement a) =>
        new(Text(a, "accent"), Text(a, "on_accent"), Text(a, "link"));

    private static string Text(JsonElement element, string name) =>
        element.GetProperty(name).GetString() ?? throw new JsonException($"{name} is null");

    private static T? Part<T>(JsonElement theme, string name, Func<JsonElement, T> parse) where T : class =>
        theme.GetProperty(name) is { ValueKind: JsonValueKind.Object } part ? parse(part) : null;
}
