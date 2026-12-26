using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Markup;
using Microsoft.UI.Xaml.Media;
using Windows.UI.ViewManagement;
using Color = global::Windows.UI.Color;
using Path = Microsoft.UI.Xaml.Shapes.Path;

namespace Aetheryte.Windows;

/// <summary>Themes: the cards on the 一般 page, and the colours and drawings they change.</summary>
public sealed partial class MainWindow
{
    private Style WindowStyle(string key) => (Style)RootGrid.Resources[key];

    private static Style ActionStyle(bool primary) =>
        (Style)Application.Current.Resources[primary ? "AccentButtonStyle" : "DefaultButtonStyle"];

    private static readonly GridLength RemainingWidth = new(1, GridUnitType.Star);

    private static Grid ContentRow(params ReadOnlySpan<(GridLength Width, FrameworkElement Child)> cells)
    {
        var row = new Grid();
        for (var i = 0; i < cells.Length; i++)
        {
            var (width, child) = cells[i];
            Grid.SetColumn(child, i);
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = width });
            row.Children.Add(child);
        }
        return row;
    }

    private const string ThemeKey = "theme";
    private static readonly (string Group, string Title, string? Note, int Columns)[] ThemeGroups =
    [
        ("general", "theme.group_general", null, 3),
        ("game", "theme.group_game", null, 4),
        ("festival", "theme.group_festival", "theme.festival_note", 5),
    ];

    private readonly IReadOnlyList<LauncherTheme> _themes = LauncherTheme.Parse(CoreBridge.ThemesJson());
    private readonly List<(Path Drawing, LauncherTheme Theme)> _themeSamples = [];
    private readonly Dictionary<SolidColorBrush, (Color Color, double Opacity)> _originalBrushes = [];
    private LauncherTheme _theme = null!;

    /// <summary>Before the first frame, so a saved theme does not flash the system one.</summary>
    private void LoadTheme()
    {
        _theme = LauncherTheme.Find(_themes, _settings.GetString(ThemeKey));
        BuildThemeCards();
        ApplyTheme();
    }

    private void PickTheme(LauncherTheme theme)
    {
        if (theme == _theme) return;
        _theme = theme;
        ApplyTheme();
        _settings.SetString(ThemeKey, theme.Id);
    }

    private void ApplyTheme()
    {
        RootGrid.RequestedTheme = _theme.Scheme switch
        {
            "light" => ElementTheme.Light,
            "dark" => ElementTheme.Dark,
            _ => ElementTheme.Default,
        };
        WindowArt.Children.Clear();
        CardArt.Children.Clear();
        LoginScene.Child = null;
        if (_theme.Art is { } art)
        {
            var scene = Drawing(art.Scene, 320, 92);
            scene.StrokeThickness = 1.1;
            LoginScene.Child = scene;
        }
        PlaceScene();
        PlaceSpots();
        ApplyThemeChrome();
    }

    /// <summary>Recolours the shared brushes, so menus and dialogs outside RootGrid change too.</summary>
    private void RecolorBrushes()
    {
        foreach (var (brush, original) in _originalBrushes)
        {
            brush.Color = original.Color;
            if (brush.Opacity != original.Opacity) brush.Opacity = original.Opacity;
        }
        _originalBrushes.Clear();
        foreach (var dark in new[] { false, true })
        {
            // The accent may have changed in Windows since, so it is never put back from memory.
            foreach (var (key, type) in SystemAccents(dark))
            {
                if (ThemeBrush(key, dark) is { } brush) brush.Color = _uiSettings.GetColorValue(type);
            }
            foreach (var (key, color) in _theme.Brushes(dark))
            {
                if (ThemeBrush(key, dark) is not { } brush) continue;
                _originalBrushes.TryAdd(brush, (brush.Color, brush.Opacity));
                brush.Color = Parse(color);
                if (_theme.FillOpacity(key, dark) is { } opacity) brush.Opacity = opacity;
            }
        }
    }

    /// <summary>WinUI's own mapping from the system accent to its brushes.</summary>
    private static IEnumerable<(string Key, UIColorType Type)> SystemAccents(bool dark)
    {
        foreach (var key in LauncherTheme.AccentFills)
        {
            yield return (key, dark ? UIColorType.AccentLight2 : UIColorType.AccentDark1);
        }
        UIColorType[] texts = dark
            ? [UIColorType.AccentLight3, UIColorType.AccentLight3, UIColorType.AccentLight2]
            : [UIColorType.AccentDark2, UIColorType.AccentDark3, UIColorType.AccentDark1];
        foreach (var pair in LauncherTheme.AccentTexts.Zip(texts)) yield return pair;
    }

    /// <summary>The brush the light or dark appearance uses; High Contrast has its own, never touched.</summary>
    private SolidColorBrush? ThemeBrush(string key, bool dark) =>
        FindBrush(RootGrid.Resources, key, dark) ?? FindBrush(Application.Current.Resources, key, dark);

    private static SolidColorBrush? FindBrush(ResourceDictionary resources, string key, bool dark)
    {
        foreach (var name in dark ? new[] { "Dark", "Default" } : ["Light"])
        {
            if (resources.ThemeDictionaries.TryGetValue(name, out var found) && found is ResourceDictionary themed
                && themed.TryGetValue(key, out var value) && value is SolidColorBrush brush)
            {
                return brush;
            }
        }
        // The last merged dictionary wins, as in XAML's own lookup.
        return resources.MergedDictionaries.Reverse()
            .Select(merged => FindBrush(merged, key, dark)).FirstOrDefault(brush => brush is not null);
    }

    /// <summary>Only behind the login fields, standing on the version line or else the button.</summary>
    private void PlaceScene()
    {
        // Row spacing lies between, once more for each empty row; the sides undo the card's padding.
        var below = VersionText.Visibility == Visibility.Visible ? -24 : -32;
        LoginScene.Margin = new Thickness(-16, 0, -16, below);
        LoginScene.Visibility = LoginScene.Child is not null && LoginWebView.Visibility == Visibility.Visible
            ? Visibility.Visible : Visibility.Collapsed;
    }

    /// <summary>After the layout pass under way, so every part has its new place.</summary>
    private void QueueSpots()
    {
        if (_theme?.Art is not null) DispatcherQueue.TryEnqueue(PlaceSpots);
    }

    /// <summary>The core decides where a festival's motifs go; the card, being solid, has its own copy.</summary>
    private void PlaceSpots()
    {
        if (_theme.Art is not { } art || LoginCard.ActualWidth == 0 || MainView.Visibility != Visibility.Visible) return;
        var login = AreaOf(LoginCard);
        var actions = AreaOf(TitleBarActions);
        var spots = ThemeSpot.Parse(CoreBridge.ThemeSpotsJson(ThemeSpot.Request(
            RootGrid.ActualWidth, RootGrid.ActualHeight, AppTitleBar.ActualHeight,
            [(0, TitleTextEnd), (actions.X, RootGrid.ActualWidth)],
            AreaOf(BannerArea), AreaOf(NewsSide), login)));
        CardArt.Clip = new RectangleGeometry
        {
            Rect = new global::Windows.Foundation.Rect(0, 0, login.Width, login.Height),
        };
        foreach (var (canvas, left, top, card) in new[] { (WindowArt, 0.0, 0.0, false), (CardArt, login.X, login.Y, true) })
        {
            while (canvas.Children.Count < spots.Count) canvas.Children.Add(Drawing(art.Motif, 24, 24));
            for (var i = 0; i < canvas.Children.Count; i++)
            {
                var drawing = (Path)canvas.Children[i];
                drawing.Visibility = i < spots.Count ? Visibility.Visible : Visibility.Collapsed;
                if (i >= spots.Count) continue;
                var spot = spots[i];
                var scale = spot.Size / 24;
                Canvas.SetLeft(drawing, spot.X - left - 12);
                Canvas.SetTop(drawing, spot.Y - top - 12);
                drawing.StrokeThickness = spot.Line / scale;
                drawing.Opacity = card ? spot.CardOpacity : spot.Opacity;
                drawing.RenderTransformOrigin = new global::Windows.Foundation.Point(0.5, 0.5);
                drawing.RenderTransform = new CompositeTransform { ScaleX = scale, ScaleY = scale, Rotation = spot.Turn };
            }
        }
    }

    /// <summary>Where the words in the title bar end, with room for a wider system font.</summary>
    private const double TitleTextEnd = 100;

    private ThemeArea AreaOf(FrameworkElement part)
    {
        var corner = part.TransformToVisual(RootGrid).TransformPoint(new global::Windows.Foundation.Point(0, 0));
        return new ThemeArea(corner.X, corner.Y, part.ActualWidth, part.ActualHeight);
    }

    private void BuildThemeCards()
    {
        ThemeList.Children.Clear();
        _themeSamples.Clear();
        foreach (var (group, title, note, columns) in ThemeGroups)
        {
            ThemeList.Children.Add(new TextBlock
            {
                Style = WindowStyle("SettingsGroupHeaderStyle"),
                Text = Words.T(title),
            });
            if (note is not null)
            {
                ThemeList.Children.Add(new TextBlock
                {
                    Margin = new Thickness(0, -4, 0, 8),
                    Style = WindowStyle("SettingsDescriptionStyle"),
                    Text = Words.T(note),
                });
            }
            var grid = new Grid { ColumnSpacing = 8, RowSpacing = 8 };
            for (var i = 0; i < columns; i++) grid.ColumnDefinitions.Add(new ColumnDefinition());
            var index = 0;
            foreach (var theme in _themes.Where(theme => theme.Group == group))
            {
                if (index % columns == 0) grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                var card = ThemeCard(theme);
                Grid.SetColumn(card, index % columns);
                Grid.SetRow(card, index / columns);
                grid.Children.Add(card);
                index++;
            }
            ThemeList.Children.Add(grid);
        }
    }

    private RadioButton ThemeCard(LauncherTheme theme)
    {
        var body = new StackPanel { Spacing = 6 };
        if (theme.Art is { } art)
        {
            var drawing = Drawing(art.Motif, 24, 24);
            _themeSamples.Add((drawing, theme));
            body.Children.Add(new Viewbox { Height = 34, Child = drawing });
        }
        else
        {
            var colors = new Grid { Height = 34, CornerRadius = new CornerRadius(4) };
            foreach (var color in theme.Swatch)
            {
                var part = new Border { Background = new SolidColorBrush(Parse(color)) };
                Grid.SetColumn(part, colors.ColumnDefinitions.Count);
                colors.ColumnDefinitions.Add(new ColumnDefinition());
                colors.Children.Add(part);
            }
            body.Children.Add(colors);
        }
        body.Children.Add(new TextBlock { HorizontalAlignment = HorizontalAlignment.Center, Text = Words.T(theme.Name) });
        if (theme.Art is null)
        {
            body.Children.Add(new TextBlock
            {
                Style = WindowStyle("SettingsDescriptionStyle"),
                Text = Words.T(theme.Description),
                TextAlignment = TextAlignment.Center,
            });
        }
        var card = new RadioButton
        {
            Style = WindowStyle("ThemeCardStyle"),
            GroupName = "Theme",
            Content = body,
            IsChecked = theme == _theme,
        };
        AutomationProperties.SetName(card, Words.T(theme.Name));
        AutomationProperties.SetHelpText(card, Words.T(theme.Description));
        card.Checked += (_, _) => PickTheme(theme);
        return card;
    }

    /// <summary>A sample shows its own festival's colour; the other drawings follow the current theme.</summary>
    private void RecolorSamples(bool dark)
    {
        foreach (var (drawing, theme) in _themeSamples)
        {
            if (_accessibility.HighContrast) drawing.ClearValue(Microsoft.UI.Xaml.Shapes.Shape.StrokeProperty);
            else if (theme.Accent(dark) is { } accent) drawing.Stroke = new SolidColorBrush(Parse(accent.Link));
        }
    }

    /// <summary>SVG path data is also XAML's path syntax; the reader is the way in from code.</summary>
    private Path Drawing(string data, double width, double height)
    {
        var path = (Path)XamlReader.Load(
            $"<Path xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" Data=\"{data}\" />");
        path.Style = WindowStyle("LineArtStyle");
        path.Width = width;
        path.Height = height;
        return path;
    }

    private static Color Parse(string hex)
    {
        var rgb = Convert.ToUInt32(hex[1..], 16);
        return ColorHelper.FromArgb(0xFF, (byte)(rgb >> 16), (byte)(rgb >> 8), (byte)rgb);
    }
}
