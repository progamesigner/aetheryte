using Aetheryte.Windows;
using Xunit;

namespace Aetheryte.Windows.Tests;

public class LauncherThemeTests
{
    private const string Reply = """
        {"ok":true,"result":[
          {"id":"system","group":"general","name":"跟隨系統","description":"a","scheme":null,"surfaces":null,
           "light":null,"dark":null,"art":null,"swatch":["#F3F3F3","#202020"]},
          {"id":"classic-ff","group":"game","name":"經典 FF","description":"b","scheme":"dark",
           "surfaces":{"window":"#22009C","card":"#2F12AA","field":"#1A0078","line":"#8F88DC","frame":"#E2E2E2","frame_width":2,
             "text":"#FFFFFF","secondary":"#CFCBF2","ok":"#8BE88B"},
           "light":{"accent":"#5150C7","on_accent":"#FFFFFF","link":"#E3CC93"},
           "dark":{"accent":"#5150C7","on_accent":"#FFFFFF","link":"#E3CC93"},"art":null,"swatch":["#22009C"]},
          {"id":"starlight","group":"festival","name":"星芒祭","description":"c","scheme":null,"surfaces":null,
           "light":{"accent":"#664229","on_accent":"#FFFFFF","link":"#664229"},
           "dark":{"accent":"#E6CF73","on_accent":"#1A1A1A","link":"#E6CF73"},
           "art":{"motif":"M1 1L2 2","scene":"M3 3L4 4"},"swatch":[]}]}
        """;

    private static readonly IReadOnlyList<LauncherTheme> All = LauncherTheme.Parse(Reply);

    [Theory]
    [InlineData(null)]
    [InlineData("from-a-newer-version")]
    public void AMissingOrUnknownThemeFollowsTheSystem(string? id)
    {
        var theme = LauncherTheme.Find(All, id);
        Assert.Equal("system", theme.Id);
        Assert.Null(theme.Scheme);
        Assert.Empty(theme.Brushes(dark: true));
        Assert.Empty(theme.Brushes(dark: false));
    }

    [Fact]
    public void AGameThemeRecoloursOnlyTheAppearanceItWasMadeFor()
    {
        var theme = LauncherTheme.Find(All, "classic-ff");
        var dark = theme.Brushes(dark: true);
        Assert.Equal("#22009C", dark["LayerFillColorDefaultBrush"]);
        Assert.Equal("#5150C7", dark["AccentFillColorDefaultBrush"]);
        Assert.Equal("#8BE88B", dark["WorldOkBrush"]);
        // Recolouring this one ends the app with an access error.
        Assert.DoesNotContain("TextFillColorPrimaryBrush", dark.Keys);
        Assert.DoesNotContain("LayerFillColorDefaultBrush", theme.Brushes(dark: false).Keys);
    }

    [Fact]
    public void AFestivalChangesTheAccentAndKeepsTheSystemsSurfaces()
    {
        var theme = LauncherTheme.Find(All, "starlight");
        Assert.Equal("M3 3L4 4", theme.Art?.Scene);
        Assert.Equal("#664229", theme.Brushes(dark: false)["AccentFillColorDefaultBrush"]);
        Assert.Equal("#1A1A1A", theme.Brushes(dark: true)["TextOnAccentFillColorPrimaryBrush"]);
        Assert.DoesNotContain("TextFillColorPrimaryBrush", theme.Brushes(dark: true).Keys);
    }

    [Fact]
    public void EveryButtonStateUsesTheThemesFillLabelAndLinkTogether()
    {
        foreach (var theme in All)
        foreach (var dark in new[] { false, true })
        {
            var brushes = theme.Brushes(dark);
            var accent = theme.Accent(dark);
            foreach (var state in new[] { "Default", "Secondary", "Tertiary" })
                Assert.Equal(accent?.Accent, brushes.GetValueOrDefault($"AccentFillColor{state}Brush"));
            foreach (var state in new[] { "Primary", "Secondary", "Tertiary" })
                Assert.Equal(accent?.Link, brushes.GetValueOrDefault($"AccentTextFillColor{state}Brush"));
            foreach (var state in new[] { "Primary", "Secondary" })
                Assert.Equal(accent?.OnAccent, brushes.GetValueOrDefault($"TextOnAccentFillColor{state}Brush"));
            Assert.DoesNotContain(brushes.Keys, key => key.Contains("Disabled"));
        }
    }
}
