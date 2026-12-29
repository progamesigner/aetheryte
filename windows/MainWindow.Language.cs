using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Aetheryte.Windows;

/// <summary>The language on the general settings page, and what a change of it draws again.</summary>
public sealed partial class MainWindow
{
    /// <summary>Set while code moves the selection, so it is not taken for the player's.</summary>
    private bool _fillingLanguages;

    /// <summary>The system's comes first, then each language under its own name.</summary>
    private void FillLanguages()
    {
        _fillingLanguages = true;
        LanguageBox.Items.Clear();
        LanguageBox.Items.Add(new ComboBoxItem { Content = Words.T("settings.language_system"), Tag = "" });
        foreach (var language in Words.Languages)
        {
            LanguageBox.Items.Add(new ComboBoxItem { Content = language.Name, Tag = language.Tag });
        }
        LanguageBox.SelectedItem = LanguageBox.Items.Cast<ComboBoxItem>().FirstOrDefault(i => (string)i.Tag == Words.Saved)
            ?? LanguageBox.Items[0];
        _fillingLanguages = false;
    }

    private void LanguageBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_fillingLanguages || LanguageBox.SelectedItem is not ComboBoxItem { Tag: string tag } || tag == Words.Saved) return;
        // The list is filled again, which it does not allow while it reports a selection.
        DispatcherQueue.TryEnqueue(() => Words.Pick(tag));
    }

    /// <summary>Everything with words in it, in the new language; the login page keeps what was typed.</summary>
    private void Speak()
    {
        RootGrid.Language = Words.Language;
        Say.Again();
        FillLanguages();
        RenderVersion();
        RenderLicenses();
        if (SettingsView.SelectedItem is NavigationViewItem page) SettingsHeader.Text = page.Content as string ?? "";
        BuildThemeCards();
        RecolorSamples(RootGrid.ActualTheme == ElementTheme.Dark);
        RenderAccounts();
        RenderUnlock();
        AccountsErrorBar.Message = _accountsError?.Shown ?? "";
        NameBanners();
        RenderBannerPause();
        RenderNews();
        if (_worlds is { } worlds) RenderWorlds(worlds);
        else if (WorldButton.Visibility == Visibility.Visible) ShowWorlds(null);
        if (_renderedConflicts is { } files) ShowConflict(files);
        SendLocale();
        RenderUpdate();
        Render();
    }

    private void RenderVersion() => AboutVersion.Text = $"{Words.T("update.version")} {LauncherVersion()}";
}
