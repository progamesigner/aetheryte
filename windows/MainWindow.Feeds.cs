using System.Globalization;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Launcher = Windows.System.Launcher;

namespace Aetheryte.Windows;

/// <summary>Renders world status, news, banners and official-site links; each hides itself when its feed fails.</summary>
public sealed partial class MainWindow
{
    private static readonly string[] WorldStatusNames =
        ["worlds.maintenance", "worlds.normal", "worlds.preferred_plus", "worlds.preferred", "worlds.congested"];

    private IReadOnlyList<NewsItem> _news = [];
    private IReadOnlyList<WorldStatus>? _worlds;
    private IReadOnlyDictionary<string, string> _siteLinks = new Dictionary<string, string>();
    private string _newsCategory = "all";
    private int _renderedNewsRows;
    private DateTime _worldsFetched;
    private bool _worldsLoading;
    private readonly List<Button> _banners = [];
    private int _bannerIndex;
    private bool _bannerPaused;
    private DispatcherQueueTimer? _bannerTimer;

    private async Task LoadFeedsAsync()
    {
        var links = _controller.FetchLinksAsync();
        var news = _controller.FetchNewsAsync();
        var worlds = _controller.FetchWorldsAsync();
        ShowLinks(await links);
        ShowNews(await news);
        ShowWorlds(await worlds);
    }

    private void ShowLinks(IReadOnlyDictionary<string, string>? links)
    {
        _siteLinks = links ?? new Dictionary<string, string>();
        SiteButton.Visibility = _siteLinks.ContainsKey("member") ? Visibility.Visible : Visibility.Collapsed;
        MoreNewsLink.Visibility = _siteLinks.ContainsKey("news") ? Visibility.Visible : Visibility.Collapsed;
    }

    private void SiteLink_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is string key && _siteLinks.TryGetValue(key, out var url)) OpenWeb(url);
    }

    private static void OpenWeb(string? url)
    {
        if (Feeds.ExternalUri(url) is { } uri) _ = Launcher.LaunchUriAsync(uri);
    }

    /// <summary>A failed feed leaves only the "更多消息" link to the official site.</summary>
    private void ShowNews(NewsFeed? feed)
    {
        _banners.Clear();
        var banners = feed?.Banners ?? [];
        for (var i = 0; i < banners.Count; i++)
        {
            var banner = banners[i];
            // A button, so keyboard and Narrator users can open the banner too.
            var button = new Button
            {
                Padding = new Thickness(0),
                BorderThickness = new Thickness(0),
                CornerRadius = new CornerRadius(0),
                HorizontalAlignment = HorizontalAlignment.Stretch,
                VerticalAlignment = VerticalAlignment.Stretch,
                HorizontalContentAlignment = HorizontalAlignment.Stretch,
                VerticalContentAlignment = VerticalAlignment.Stretch,
                Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent),
                Content = new Image { Source = new BitmapImage(banner.Image), Stretch = Stretch.UniformToFill },
            };
            var link = banner.Link;
            button.Click += (_, _) => OpenWeb(link);
            _banners.Add(button);
        }

        NameBanners();
        var rotates = banners.Count > 1;
        BannerPips.NumberOfPages = banners.Count;
        BannerControls.Visibility = rotates ? Visibility.Visible : Visibility.Collapsed;
        // Without system animations the banners only change when the user flips them.
        _bannerPaused = !_uiSettings.AnimationsEnabled;
        BannerPause.Visibility = _uiSettings.AnimationsEnabled ? Visibility.Visible : Visibility.Collapsed;
        RenderBannerPause();
        ShowBanner(0);
        if (rotates) StartBannerTimer();

        _news = feed?.Items ?? [];
        NewsFilter.Visibility = feed is null ? Visibility.Collapsed : Visibility.Visible;
        if (feed is not null && NewsFilter.SelectedItem is null) NewsFilter.SelectedItem = NewsFilter.Items[0];
        RenderNews();
    }

    private void NameBanners()
    {
        for (var i = 0; i < _banners.Count; i++)
        {
            AutomationProperties.SetName(
                _banners[i], Words.T("banner.position", ("n", $"{i + 1}"), ("total", $"{_banners.Count}")));
        }
    }

    private void StartBannerTimer()
    {
        _bannerTimer ??= DispatcherQueue.CreateTimer();
        _bannerTimer.Interval = TimeSpan.FromSeconds(6);
        _bannerTimer.Tick -= BannerTimer_Tick;
        _bannerTimer.Tick += BannerTimer_Tick;
        _bannerTimer.Start();
    }

    private void BannerTimer_Tick(DispatcherQueueTimer sender, object args)
    {
        if (_bannerPaused || !_uiSettings.AnimationsEnabled || _banners.Count < 2 || MainView.Visibility != Visibility.Visible) return;
        ShowBanner(_bannerIndex + 1);
    }

    /// <summary>Shows banner <paramref name="index"/>, wrapping at both ends.</summary>
    private void ShowBanner(int index)
    {
        if (_banners.Count == 0)
        {
            BannerHost.Content = null;
            return;
        }
        _bannerIndex = (index % _banners.Count + _banners.Count) % _banners.Count;
        BannerHost.Content = _banners[_bannerIndex];
        if (BannerPips.SelectedPageIndex != _bannerIndex) BannerPips.SelectedPageIndex = _bannerIndex;
    }

    /// <summary>A manual pick restarts the interval, so it stays up for a full turn.</summary>
    private void PickBanner(int index)
    {
        ShowBanner(index);
        if (_bannerTimer?.IsRunning == true)
        {
            _bannerTimer.Stop();
            _bannerTimer.Start();
        }
    }

    private void BannerPrevious_Click(object sender, RoutedEventArgs e) => PickBanner(_bannerIndex - 1);

    private void BannerNext_Click(object sender, RoutedEventArgs e) => PickBanner(_bannerIndex + 1);

    private void BannerPause_Click(object sender, RoutedEventArgs e)
    {
        _bannerPaused = !_bannerPaused;
        RenderBannerPause();
    }

    private void RenderBannerPause()
    {
        var label = Words.T(_bannerPaused ? "banner.resume" : "banner.pause");
        BannerPauseGlyph.Glyph = _bannerPaused ? "\uE768" : "\uE769";
        ToolTipService.SetToolTip(BannerPause, label);
        AutomationProperties.SetName(BannerPause, label);
    }

    private void BannerPips_SelectedIndexChanged(PipsPager sender, PipsPagerSelectedIndexChangedEventArgs args)
    {
        if (sender.SelectedPageIndex != _bannerIndex) PickBanner(sender.SelectedPageIndex);
    }

    private void MainView_SizeChanged(object sender, SizeChangedEventArgs e) =>
        BannerArea.Height = Math.Round((e.NewSize.Width - MainView.Padding.Left - MainView.Padding.Right) / 3);

    private void NewsFilter_SelectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        _newsCategory = sender.SelectedItem?.Tag as string ?? "all";
        RenderNews();
    }

    private void RenderNews()
    {
        NewsList.Children.Clear();
        var fits = NewsRowsThatFit();
        _renderedNewsRows = fits;
        var tagWidth = NewsTagWidth();
        foreach (var item in _news.Where(n => _newsCategory == "all" || n.Category == _newsCategory).Take(fits))
        {
            var row = new Grid { ColumnSpacing = 12 };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(tagWidth) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var tag = new TextBlock
            {
                Text = NewsTag(item.Category),
                FontSize = 12,
                FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
                VerticalAlignment = VerticalAlignment.Center,
                Style = TextStyle(item.Category switch
                {
                    "event" => "AccentTextStyle",
                    "update" => "SuccessTextStyle",
                    "maint" => "CautionTextStyle",
                    _ => "SecondaryTextStyle",
                }),
            };
            var title = new TextBlock
            {
                Text = item.Pinned ? Words.T("news.pinned", ("title", item.Title)) : item.Title,
                TextTrimming = TextTrimming.CharacterEllipsis,
                VerticalAlignment = VerticalAlignment.Center,
            };
            var date = new TextBlock
            {
                Text = ShortDate(item.Date),
                FontSize = 12,
                VerticalAlignment = VerticalAlignment.Center,
                Style = TextStyle("SecondaryTextStyle"),
            };
            Grid.SetColumn(title, 1);
            Grid.SetColumn(date, 2);
            row.Children.Add(tag);
            row.Children.Add(title);
            row.Children.Add(date);

            var button = new Button { Style = (Style)RootGrid.Resources["NewsRowStyle"], Content = row };
            ToolTipService.SetToolTip(button, item.Title);
            AutomationProperties.SetName(button, $"{tag.Text}, {item.Title}, {item.Date}");
            var link = item.Link;
            button.Click += (_, _) => OpenWeb(link);
            NewsList.Children.Add(button);
        }
        FillNewsArea();
        if (NewsList.Children.Count == 0 && _news.Count > 0)
        {
            NewsList.Children.Add(new TextBlock { Text = Words.T("news.empty"), Margin = new Thickness(12, 8, 12, 8), Style = TextStyle("SecondaryTextStyle") });
        }
    }

    private static string NewsTag(string category) => Words.T(category switch
    {
        "event" => "news.event",
        "update" => "news.update",
        "maint" => "news.maintenance",
        _ => "news.other",
    });

    /// <summary>As wide as the longest tag of the language, so the titles start in one line.</summary>
    private static double NewsTagWidth() => Math.Max(44, new[] { "event", "update", "maint", "other" }.Max(category =>
    {
        var tag = new TextBlock { Text = NewsTag(category), FontSize = 12, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold };
        tag.Measure(new global::Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
        return Math.Ceiling(tag.DesiredSize.Width);
    }));

    /// <summary>
    /// Stretches the rows so they fill the list exactly and the last one ends level with the login
    /// card. Slot edges are rounded in physical pixels, so this holds at any scale.
    /// </summary>
    private void FillNewsArea()
    {
        var rows = NewsList.Children.OfType<Button>().ToList();
        if (rows.Count == 0) return;
        var scale = NewsArea.XamlRoot?.RasterizationScale ?? 1;
        var total = (NewsArea.ActualHeight + NewsRowGap) * scale;
        double Edge(int i) => Math.Round(i * total / rows.Count) / scale;
        for (var i = 0; i < rows.Count; i++)
        {
            var last = i == rows.Count - 1;
            rows[i].Height = Math.Max(1, Edge(i + 1) - Edge(i) - NewsRowGap);
            rows[i].Margin = new Thickness(0, 0, 0, last ? 0 : NewsRowGap);
        }
    }

    private const double NewsRowGap = 2;

    /// <summary>News rows are at least 38 high with 2 between; at least one row shows.</summary>
    private int NewsRowsThatFit() => Math.Max(1, (int)((NewsArea.ActualHeight + 2) / 40));

    private void NewsArea_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (NewsRowsThatFit() != _renderedNewsRows) RenderNews();
        else FillNewsArea();
    }

    private Style TextStyle(string key) => (Style)RootGrid.Resources[key];

    /// <summary>"12/16" like the artboard when the feed gives a full date; anything else as given.</summary>
    private static string ShortDate(string date) =>
        DateTime.TryParse(date, CultureInfo.InvariantCulture, DateTimeStyles.None, out var parsed)
            ? parsed.ToString("MM/dd", CultureInfo.InvariantCulture)
            : date;

    private void ShowWorlds(IReadOnlyList<WorldStatus>? worlds)
    {
        WorldButton.Visibility = Visibility.Visible;
        if (worlds is null || worlds.Count == 0)
        {
            // A failed or empty refresh keeps the last good list; without one, the status is unknown.
            if (_worldsFetched != default) return;
            WorldList.Children.Clear();
            WorldList.Children.Add(new TextBlock { Text = Words.T("worlds.unavailable"), Style = TextStyle("SecondaryTextStyle") });
            SetWorldTone("WorldIconUnknownStyle", Words.T("worlds.unavailable_label"));
            return;
        }
        _worlds = worlds;
        _worldsFetched = DateTime.Now;
        RenderWorlds(worlds);
    }

    private void RenderWorlds(IReadOnlyList<WorldStatus> worlds)
    {
        WorldList.Children.Clear();
        foreach (var world in worlds) WorldList.Children.Add(WorldRow(world));

        // Only maintenance colours the button, as in the design canvas.
        if (worlds.Any(w => w.Status == 0)) SetWorldTone("WorldIconDownStyle", Words.T("worlds.maintenance_label"));
        else SetWorldTone("WorldIconNormalStyle", Words.T("worlds.title"));
        UpdateWorldsAge();
    }

    private void SetWorldTone(string style, string label)
    {
        WorldIcon.Style = (Style)RootGrid.Resources[style];
        ToolTipService.SetToolTip(WorldButton, label);
        AutomationProperties.SetName(WorldButton, label);
    }

    /// <summary>Maintenance is red and preferred worlds green; normal and congested read as text.</summary>
    private static string WorldTextStyle(int status) => status switch
    {
        0 => "WorldDownTextStyle",
        2 or 3 => "WorldOkTextStyle",
        _ => "PrimaryTextStyle",
    };

    private Border WorldRow(WorldStatus world)
    {
        var row = new Grid { ColumnSpacing = 10, MinHeight = 34 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(22) });

        var dot = new TextBlock
        {
            Text = "●",
            FontSize = 10,
            VerticalAlignment = VerticalAlignment.Center,
            Style = TextStyle(world.Status == 0 ? "WorldDownTextStyle" : "WorldOkTextStyle"),
        };
        var title = new TextBlock
        {
            Text = world.Name,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Center,
        };
        var statusText = new TextBlock
        {
            Text = Words.T(
                world.Status >= 0 && world.Status < WorldStatusNames.Length ? WorldStatusNames[world.Status] : "common.unknown"),
            VerticalAlignment = VerticalAlignment.Center,
            Style = TextStyle(WorldTextStyle(world.Status)),
        };
        var createLabel = Words.T(world.CanCreate ? "worlds.creation_open" : "worlds.creation_closed");
        var create = new TextBlock
        {
            Text = world.CanCreate ? "" : "",
            // SymbolThemeFontFamily is a theme resource the Resources indexer cannot reach.
            FontFamily = new FontFamily("Segoe Fluent Icons,Segoe MDL2 Assets"),
            FontSize = 14,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
            Style = TextStyle(world.CanCreate ? "WorldOkTextStyle" : "WorldDownTextStyle"),
        };
        ToolTipService.SetToolTip(create, createLabel);
        AutomationProperties.SetName(create, createLabel);
        Grid.SetColumn(title, 1);
        Grid.SetColumn(statusText, 2);
        Grid.SetColumn(create, 3);
        row.Children.Add(dot);
        row.Children.Add(title);
        row.Children.Add(statusText);
        row.Children.Add(create);
        return new Border { Style = (Style)RootGrid.Resources["DividerStyle"], Child = row };
    }

    /// <summary>Refreshes on open when the list is over a minute old.</summary>
    private async void WorldFlyout_Opening(object? sender, object e)
    {
        UpdateWorldsAge();
        if (_worldsLoading || DateTime.Now - _worldsFetched < TimeSpan.FromMinutes(1)) return;
        _worldsLoading = true;
        try
        {
            ShowWorlds(await _controller.FetchWorldsAsync());
        }
        finally
        {
            _worldsLoading = false;
        }
    }

    private void UpdateWorldsAge() => WorldUpdated.Text = Feeds.UpdatedText(_worldsFetched, DateTime.Now);
}
