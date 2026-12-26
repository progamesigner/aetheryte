using System.Xml.Linq;
using Xunit;

namespace Aetheryte.Windows.Tests;

public class ButtonStyleTests
{
    private static readonly XDocument Window = XDocument.Load(Path.Combine(AppContext.BaseDirectory, "MainWindow.xaml"));
    private static readonly XNamespace X = "http://schemas.microsoft.com/winfx/2006/xaml";
    private static readonly XNamespace Ui = Window.Root!.Name.Namespace;
    private static readonly Dictionary<string, XElement> Styles = Window.Descendants(Ui + "Style")
        .Where(style => style.Attribute(X + "Key") is not null)
        .ToDictionary(style => (string)style.Attribute(X + "Key")!);

    [Theory]
    [InlineData("BannerPrevious")]
    [InlineData("BannerNext")]
    public void BannerScrimStaysBehindTheArrowWhenWinUIReplacesItsBackground(string name)
    {
        var arrow = Window.Descendants(Ui + "Button").Single(b => (string?)b.Attribute(X + "Name") == name);
        Assert.Equal("{StaticResource BannerNavBackdropStyle}", (string?)arrow.Parent!.Attribute("Style"));
        var background = Styles["BannerNavBackdropStyle"].Elements(Ui + "Setter")
            .Single(s => (string?)s.Attribute("Property") == "Background");
        Assert.Equal("{StaticResource BannerScrimBrush}", (string?)background.Attribute("Value"));
    }

    [Fact]
    public void UpdatePillKeepsProgressVisibleAndEmphasizesOnlyAnExpandedRestart()
    {
        foreach (var stage in new[] { UpdateStage.Available, UpdateStage.Downloading, UpdateStage.Ready })
        foreach (var later in new[] { false, true })
        foreach (var open in new[] { false, true })
        {
            var pill = UpdateStatus.Pill(stage, later, open);
            var style = Styles[pill.Style];
            Assert.Equal("Button", (string?)style.Attribute("TargetType"));
            Assert.Equal(later && !open && stage != UpdateStage.Downloading, pill.Collapsed);
            var expected = pill.Collapsed ? "TitleBarButtonStyle"
                : stage == UpdateStage.Ready ? "AccentButtonStyle" : "DefaultButtonStyle";
            Assert.Equal($"{{StaticResource {expected}}}", (string?)style.Attribute("BasedOn"));
        }
    }

    // Style keys exposed by WinUI's XamlControlsResources (themeresources.xaml), not generic.xaml.
    private static readonly HashSet<string> KnownThemeStyleKeys =
    [
        "AccentButtonStyle",
        "BodyStrongTextBlockStyle",
        "CaptionTextBlockStyle",
        "DefaultButtonStyle",
        "DefaultMenuFlyoutPresenterStyle",
    ];

    [Fact]
    public void ButtonColorsComeFromStylesThatKeepTheNativeControlTemplate()
    {
        foreach (var type in new[] { "Button", "DropDownButton" })
        foreach (var button in Window.Descendants(Ui + type))
        {
            Assert.Null(button.Attribute("Background"));
            Assert.Null(button.Attribute("Foreground"));
            Assert.Null(button.Attribute("BorderBrush"));
        }
        foreach (var style in Styles.Values.Where(s => (string?)s.Attribute("TargetType") is "Button" or "DropDownButton"))
        {
            if ((string?)style.Attribute("TargetType") == "Button")
                Assert.NotNull(style.Attribute("BasedOn"));
            Assert.DoesNotContain(style.Elements(Ui + "Setter"), s => (string?)s.Attribute("Property") == "Template");
        }
    }

    [Fact]
    public void StyleBasedOnReferencesResolveInXamlControlsResources()
    {
        foreach (var style in Styles.Values)
        {
            var basedOn = (string?)style.Attribute("BasedOn");
            if (basedOn is null)
                continue;
            Assert.StartsWith("{StaticResource ", basedOn);
            Assert.EndsWith("}", basedOn);
            var key = basedOn["{StaticResource ".Length..^1].Trim();
            Assert.True(
                Styles.ContainsKey(key) || KnownThemeStyleKeys.Contains(key),
                $"Style '{(string)style.Attribute(X + "Key")!}' BasedOn '{key}' is not defined locally or in XamlControlsResources.");
        }
    }
}
