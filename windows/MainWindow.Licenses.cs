using System.Text.Json;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;

namespace Aetheryte.Windows;

public sealed partial class MainWindow
{
    private sealed record LicenseDocument(string Name, string Version, string License, string Path, long Size);
    private readonly Dictionary<string, (string Text, bool Failed)> _licenseTexts = [];
    private List<LicenseDocument>? _licenses;
    private bool _licensesLoading;
    private string _licenseStatus = "licenses.loading";
    private static string LicenseRoot => Path.Combine(AppContext.BaseDirectory, "licenses");

    private static string LicenseWord(string value) => value switch
    {
        "licenses.rust" => Words.T("licenses.rust"),
        "licenses.notices" => Words.T("licenses.notices"),
        _ => value
    };

    private async Task LoadLicensesAsync()
    {
        if (_licensesLoading || _licenses is not null) return;
        _licensesLoading = true;
        RenderLicenses();
        try
        {
            using var json = JsonDocument.Parse(await File.ReadAllTextAsync(Path.Combine(LicenseRoot, "list.json")));
            _licenses = json.RootElement.EnumerateArray().Select(row => new LicenseDocument(
                row[0].GetString()!, row[1].GetString()!, row[2].GetString()!,
                row[3].GetString()!, row[4].GetInt64())).ToList();
            _licenseStatus = "";
        }
        catch
        {
            _licenses = [];
            _licenseStatus = "licenses.failed";
        }
        _licensesLoading = false;
        RenderLicenses();
    }

    private void LicenseSearch_TextChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) => RenderLicenses();

    private void LicenseToolbar_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        var narrow = e.NewSize.Width < 540;
        Grid.SetRow(LicenseSearch, narrow ? 1 : 0);
        Grid.SetColumn(LicenseSearch, narrow ? 0 : 1);
        Grid.SetColumnSpan(LicenseSearch, narrow ? 2 : 1);
        LicenseSearch.Margin = new Thickness(narrow ? 0 : 12, narrow ? 8 : 0, 0, 0);
    }

    private void RenderLicenses()
    {
        if (LicenseList is null) return;
        LicenseSearch.PlaceholderText = Words.T("licenses.search");
        var query = LicenseSearch.Text.Trim();
        var visible = (_licenses ?? []).Where(row => new[] { LicenseWord(row.Name), row.Version, row.Path, LicenseWord(row.License) }
            .Any(value => value.Contains(query, StringComparison.OrdinalIgnoreCase))).ToList();
        LicenseList.Items.Clear();
        LicenseCount.Text = Words.T("licenses.count", ("n", visible.Count.ToString()));
        LicenseStatus.Text = Words.T(_licenseStatus.Length > 0 ? _licenseStatus : "licenses.empty");
        LicenseStatus.Visibility = _licenseStatus.Length > 0 || visible.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        foreach (var row in visible) LicenseList.Items.Add(LicenseRow(row));
        FindScrollViewer(LicenseList)?.ChangeView(null, 0, null, true);
    }

    private static ScrollViewer? FindScrollViewer(DependencyObject root)
    {
        if (root is ScrollViewer scroll) return scroll;
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
            if (FindScrollViewer(VisualTreeHelper.GetChild(root, i)) is { } found) return found;
        return null;
    }

    private Expander LicenseRow(LicenseDocument document)
    {
        var header = new Grid { ColumnSpacing = 12 };
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        header.Children.Add(new FontIcon { Glyph = "\uE8A5", FontSize = 20 });
        var labels = new StackPanel { Spacing = 3 };
        var name = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        name.Children.Add(new TextBlock { Text = LicenseWord(document.Name), FontWeight = FontWeights.SemiBold });
        name.Children.Add(new TextBlock { Text = document.Version, Style = (Style)RootGrid.Resources["SettingsDescriptionStyle"] });
        labels.Children.Add(name);
        labels.Children.Add(new TextBlock { Text = document.Path, TextTrimming = TextTrimming.CharacterEllipsis,
            Style = (Style)RootGrid.Resources["SettingsDescriptionStyle"], FontFamily = new FontFamily("Consolas") });
        Grid.SetColumn(labels, 1);
        header.Children.Add(labels);
        var license = new TextBlock { Text = LicenseWord(document.License), VerticalAlignment = VerticalAlignment.Center,
            MaxWidth = 150, TextTrimming = TextTrimming.CharacterEllipsis, Style = (Style)RootGrid.Resources["SettingsDescriptionStyle"] };
        ToolTipService.SetToolTip(license, LicenseWord(document.License));
        Grid.SetColumn(license, 2);
        header.Children.Add(license);
        var expander = new Expander { Header = header, HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch };
        AutomationProperties.SetName(expander, $"{LicenseWord(document.Name)} {document.Version} {document.Path}");
        var loaded = false;
        expander.Expanding += async (_, _) =>
        {
            if (loaded) return;
            loaded = true;
            var body = new StackPanel { Spacing = 8 };
            var status = new TextBlock { Text = Words.T("licenses.loading"), TextWrapping = TextWrapping.Wrap };
            body.Children.Add(status);
            expander.Content = body;
            if (!_licenseTexts.TryGetValue(document.Path, out var result))
            {
                try { result = (await File.ReadAllTextAsync(Path.Combine(LicenseRoot, document.Path)), false); }
                catch { result = ("", true); }
                _licenseTexts[document.Path] = result;
            }
            if (result.Failed) { status.Text = Words.T("licenses.failed"); return; }
            body.Children.Clear();
            var text = new TextBox { IsReadOnly = true, AcceptsReturn = true, Text = result.Text,
                TextWrapping = TextWrapping.Wrap, Height = 220, BorderThickness = new Thickness(0),
                FontFamily = new FontFamily("Consolas"), HorizontalAlignment = HorizontalAlignment.Stretch };
            ScrollViewer.SetHorizontalScrollBarVisibility(text, ScrollBarVisibility.Disabled);
            ScrollViewer.SetVerticalScrollBarVisibility(text, ScrollBarVisibility.Auto);
            var toolbar = new Grid();
            toolbar.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            toolbar.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var size = document.Size < 1024 ? $"{document.Size} B" : document.Size < 1024 * 1024
                ? $"{document.Size / 1024.0:0.0} KB" : $"{document.Size / (1024.0 * 1024):0.0} MB";
            toolbar.Children.Add(new TextBlock { Text = size, VerticalAlignment = VerticalAlignment.Center,
                Style = (Style)RootGrid.Resources["SettingsDescriptionStyle"] });
            var copy = new Button { Content = Words.T("licenses.copy") };
            copy.Click += async (_, _) =>
            {
                try
                {
                    var data = new DataPackage();
                    data.SetText(result.Text);
                    Clipboard.SetContent(data);
                    copy.Content = Words.T("licenses.copied");
                    await Task.Delay(1500);
                    copy.Content = Words.T("licenses.copy");
                }
                catch
                {
                    text.Focus(FocusState.Programmatic);
                    text.SelectAll();
                    copy.Content = Words.T("licenses.selected");
                }
            };
            Grid.SetColumn(copy, 1);
            toolbar.Children.Add(copy);
            body.Children.Add(toolbar);
            body.Children.Add(text);
        };
        return expander;
    }
}
