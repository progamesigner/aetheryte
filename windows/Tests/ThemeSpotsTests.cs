using System.Text.Json;
using Aetheryte.Windows;
using Xunit;

namespace Aetheryte.Windows.Tests;

public class ThemeSpotsTests
{
    [Fact]
    public void TheRequestNamesEveryPartOfTheWindow()
    {
        var json = ThemeSpot.Request(
            1200, 860, 48, [(0, 100), (850, 1200)], new(24, 72, 1152, 384), new(24, 472, 776, 364), new(816, 472, 360, 364));
        using var doc = JsonDocument.Parse(json);
        var root = doc.RootElement;
        Assert.Equal(1200, root.GetProperty("width").GetDouble());
        Assert.Equal(48, root.GetProperty("title_height").GetDouble());
        Assert.Equal(850, root.GetProperty("title_taken")[1][0].GetDouble());
        Assert.Equal(384, root.GetProperty("banner").GetProperty("h").GetDouble());
        Assert.Equal(776, root.GetProperty("news").GetProperty("w").GetDouble());
        Assert.Equal(816, root.GetProperty("login").GetProperty("x").GetDouble());
    }

    [Fact]
    public void SpotsComeFromTheReplyAndARefusalGivesNone()
    {
        var spots = ThemeSpot.Parse("""
            {"ok":true,"result":[{"x":1132,"y":516.5,"size":156,"turn":-14,"line":2.6,"opacity":0.4,"card_opacity":0.2}]}
            """);
        Assert.Equal([new ThemeSpot(1132, 516.5, 156, -14, 2.6, 0.4, 0.2)], spots);
        Assert.Empty(ThemeSpot.Parse("""{"ok":false,"error":"invalid request"}"""));
    }
}
