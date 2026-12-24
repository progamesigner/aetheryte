using System.Text.Json;

namespace Aetheryte.Windows;

/// <summary>A part of the main window, in DIPs from its top left corner.</summary>
internal readonly record struct ThemeArea(double X, double Y, double Width, double Height);

/// <summary>One motif to stroke, turned clockwise by <c>Turn</c> degrees around its centre.</summary>
internal sealed record ThemeSpot(double X, double Y, double Size, double Turn, double Line, double Opacity, double CardOpacity)
{
    /// <summary>What the core needs to place a festival's motifs; the areas taken are left and right ends.</summary>
    public static string Request(
        double width, double height, double titleHeight, IEnumerable<(double Left, double Right)> titleTaken,
        ThemeArea banner, ThemeArea news, ThemeArea login) => Json.Object(w =>
    {
        w.WriteNumber("width", width);
        w.WriteNumber("height", height);
        w.WriteNumber("title_height", titleHeight);
        w.WriteStartArray("title_taken");
        foreach (var (left, right) in titleTaken)
        {
            w.WriteStartArray();
            w.WriteNumberValue(left);
            w.WriteNumberValue(right);
            w.WriteEndArray();
        }
        w.WriteEndArray();
        foreach (var (name, area) in new[] { ("banner", banner), ("news", news), ("login", login) })
        {
            w.WriteStartObject(name);
            w.WriteNumber("x", area.X);
            w.WriteNumber("y", area.Y);
            w.WriteNumber("w", area.Width);
            w.WriteNumber("h", area.Height);
            w.WriteEndObject();
        }
    });

    /// <summary>The spots from the core's reply; a refused layout gives none.</summary>
    public static IReadOnlyList<ThemeSpot> Parse(string json)
    {
        using var doc = JsonDocument.Parse(json);
        if (!doc.RootElement.TryGetProperty("result", out var result)) return [];
        return [.. result.EnumerateArray().Select(spot => new ThemeSpot(
            Number(spot, "x"), Number(spot, "y"), Number(spot, "size"), Number(spot, "turn"),
            Number(spot, "line"), Number(spot, "opacity"), Number(spot, "card_opacity")))];
    }

    private static double Number(JsonElement spot, string name) => spot.GetProperty(name).GetDouble();
}
