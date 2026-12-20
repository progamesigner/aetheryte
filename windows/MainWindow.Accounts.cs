using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace Aetheryte.Windows;

/// <summary>Saved accounts: the account menu, the 帳號 settings page and filling the login page.</summary>
public sealed partial class MainWindow
{
    /// <summary>The account card and its menu: the picked account, else the email typed into the page.</summary>
    private void RenderAccounts()
    {
        var selected = _accounts.Selected;
        var label = selected?.Label ?? (_email.Length == 0 ? "尚未輸入帳號" : _email);
        AccountName.Text = label;
        AccountPicture.Initials = label.Length == 0 || selected is null && _email.Length == 0
            ? ""
            : char.ToUpperInvariant(label[0]).ToString();
        AccountMenu.Items.Clear();
        foreach (var account in _accounts.Here)
        {
            var item = new RadioMenuFlyoutItem
            {
                Text = account.Label,
                GroupName = "accounts",
                IsChecked = account.Id == selected?.Id,
            };
            ToolTipService.SetToolTip(item, account.Email);
            var id = account.Id;
            item.Click += (_, _) => PickAccount(id);
            AccountMenu.Items.Add(item);
        }
        if (AccountMenu.Items.Count > 0) AccountMenu.Items.Add(new MenuFlyoutSeparator());
        var add = new MenuFlyoutItem { Text = "新增帳號…" };
        add.Click += (_, _) => _ = EditAccountAsync(null);
        AccountMenu.Items.Add(add);
        var manage = new MenuFlyoutItem { Text = "管理帳號…" };
        manage.Click += (_, _) => OpenSettings("accounts");
        AccountMenu.Items.Add(manage);
        AccountButton.IsEnabled = _controller.CanChangeSettings;
        RenderAccountsPage();
    }

    /// <summary>One card per account with its email and whether its password is saved.</summary>
    private void RenderAccountsPage()
    {
        AccountsList.Children.Clear();
        AccountsEmpty.Visibility = _accounts.Here.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        foreach (var account in _accounts.Here)
        {
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(new TextBlock { Text = account.Label, TextTrimming = TextTrimming.CharacterEllipsis });
            text.Children.Add(new TextBlock
            {
                Text = $"{account.Email} · {(account.SavedPassword ? "已儲存密碼" : "未儲存密碼")}",
                Style = (Style)RootGrid.Resources["SettingsDescriptionStyle"],
            });
            var edit = new Button { Content = "編輯…", VerticalAlignment = VerticalAlignment.Center };
            AutomationPropertiesName(edit, $"編輯 {account.Label}");
            var remove = new Button { Content = "移除…", VerticalAlignment = VerticalAlignment.Center };
            AutomationPropertiesName(remove, $"移除 {account.Label}");
            var id = account.Id;
            edit.Click += (_, _) => _ = EditAccountAsync(id);
            remove.Click += (_, _) => _ = RemoveAccountAsync(id);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            buttons.Children.Add(edit);
            buttons.Children.Add(remove);
            var picture = new PersonPicture { Width = 32, Height = 32, Initials = account.Label.Length > 0 ? char.ToUpperInvariant(account.Label[0]).ToString() : "" };
            var card = new Grid { Style = (Style)RootGrid.Resources["SettingsCardStyle"], ColumnSpacing = 16 };
            card.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            card.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            card.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            Grid.SetColumn(text, 1);
            Grid.SetColumn(buttons, 2);
            card.Children.Add(picture);
            card.Children.Add(text);
            card.Children.Add(buttons);
            AccountsList.Children.Add(card);
        }
    }

    private static void AutomationPropertiesName(DependencyObject element, string name) =>
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(element, name);

    private void AddAccount_Click(object sender, RoutedEventArgs e) => _ = EditAccountAsync(null);

    /// <summary>Refused while a login may be under way; switching then would change it.</summary>
    private void PickAccount(string id)
    {
        if (_controller.CanChangeSettings && _accounts.Selected?.Id != id && _accounts.Select(id)) FillPage();
        RenderAccounts();
    }

    /// <summary>Sends the picked account's email, then its saved password once read.</summary>
    private void FillPage()
    {
        if (_accounts.Selected is not { } account || _controller.Phase != LaunchPhase.Ready) return;
        PostPrefill(account.Email, "");
        FillPassword();
    }

    private void PostPrefill(string email, string password) => PostToPage(Json.Object(w =>
    {
        w.WriteString("type", "prefill");
        w.WriteString("email", email);
        w.WriteString("password", password);
    }));

    /// <summary>The Credential Manager is read off the UI thread; the page only gets it while still waiting.</summary>
    private async void FillPassword()
    {
        if (_accounts.Selected is not { SavedPassword: true } account) return;
        var (ok, password, kind) = await SecretAsync("get", account.Id, null);
        if (!ok)
        {
            ShowAccountsError(kind);
            return;
        }
        if (password is null || _accounts.Selected?.Id != account.Id || _controller.Phase != LaunchPhase.Ready) return;
        PostPrefill(account.Email, password);
    }

    /// <summary>新增帳號 (null) or 編輯帳號. An empty password keeps the saved one; 儲存密碼 off forgets it.</summary>
    private async Task EditAccountAsync(string? id)
    {
        var account = id is null ? null : _accounts.Find(id);
        if (id is not null && account is null) return;
        var saved = account?.SavedPassword == true;
        var name = new TextBox { Header = "名稱（選填）", MaxLength = 32, Text = account?.Name ?? "" };
        var email = new TextBox
        {
            Header = "電子郵件",
            InputScope = new InputScope { Names = { new InputScopeName(InputScopeNameValue.EmailSmtpAddress) } },
            Text = account?.Email ?? (_accounts.Selected is null ? _email : ""),
        };
        var remember = new ToggleSwitch { Header = "儲存密碼", IsOn = saved || account is null, OnContent = "存在 Windows 認證管理員", OffContent = "不儲存" };
        var password = new PasswordBox { Header = saved ? "新密碼（留空表示不變更）" : "密碼" };
        remember.Toggled += (_, _) => password.IsEnabled = remember.IsOn;
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = account is null ? "新增帳號" : "編輯帳號",
            Content = new StackPanel { Spacing = 12, MinWidth = 320, Children = { name, email, remember, password } },
            PrimaryButtonText = account is null ? "新增" : "儲存",
            CloseButtonText = "取消",
            DefaultButton = ContentDialogButton.Primary,
            IsPrimaryButtonEnabled = email.Text.Contains('@'),
        };
        email.TextChanged += (_, _) => dialog.IsPrimaryButtonEnabled = email.Text.Contains('@');
        if (await _dialogs.ShowAsync(() => dialog.ShowAsync().AsTask()) != ContentDialogResult.Primary) return;

        if (account is null)
        {
            account = _accounts.Add(name.Text, email.Text);
            if (account is null)
            {
                ShowAccountsError("save");
                return;
            }
        }
        else if (!_accounts.Edit(account.Id, name.Text, email.Text))
        {
            ShowAccountsError("save");
            return;
        }
        RenderAccounts();
        if (remember.IsOn && password.Password.Length > 0) await StorePasswordAsync(account.Id, password.Password);
        else if (!remember.IsOn && saved) await StorePasswordAsync(account.Id, null);
        if (_accounts.Selected?.Id == account.Id) FillPage();
    }

    private async Task RemoveAccountAsync(string id)
    {
        if (_accounts.Find(id) is not { } account) return;
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = "移除帳號？",
            Content = $"「{account.Label}」和它儲存的密碼都會從這台電腦移除。",
            PrimaryButtonText = "移除",
            CloseButtonText = "取消",
            DefaultButton = ContentDialogButton.Close,
        };
        if (await _dialogs.ShowAsync(() => dialog.ShowAsync().AsTask()) != ContentDialogResult.Primary) return;
        if (!_accounts.Remove(id))
        {
            ShowAccountsError("save");
            return;
        }
        RenderAccounts();
        if (account.SavedPassword)
        {
            var (ok, _, kind) = await SecretAsync("delete", id, null);
            if (!ok) ShowAccountsError(kind);
        }
    }

    /// <summary>Saves the password, or forgets the saved one for null, and records which it is.</summary>
    private async Task StorePasswordAsync(string id, string? password)
    {
        var (ok, _, kind) = await SecretAsync(password is null ? "delete" : "set", id, password);
        if (ok) _accounts.SetSavedPassword(id, password is not null);
        else ShowAccountsError(kind);
        RenderAccounts();
    }

    private void ShowAccountsError(string? kind)
    {
        AccountsErrorBar.Message = kind switch
        {
            "save" => "無法儲存設定，請確認資料夾可以寫入。",
            "unavailable" => "找不到 Windows 認證管理員，無法讀取或儲存密碼。",
            _ => "無法存取 Windows 認證管理員裡的密碼。",
        };
        AccountsErrorBar.IsOpen = true;
    }

    /// <summary>Runs a secret request on the thread pool: (ok, the secret for get, the failure kind).</summary>
    private static Task<(bool Ok, string? Value, string? Kind)> SecretAsync(string op, string id, string? value) =>
        Task.Run(() =>
        {
            var request = Json.Object(w =>
            {
                w.WriteString("op", op);
                w.WriteString("account", id);
                w.WriteString("kind", "password");
                if (value is not null) w.WriteString("value", value);
            });
            using var doc = JsonDocument.Parse(CoreBridge.SecretJson(request));
            var root = doc.RootElement;
            return root.TryGetProperty("ok", out var ok) && ok.ValueKind == JsonValueKind.True
                ? (true, root.TryGetProperty("result", out var r) && r.ValueKind == JsonValueKind.String ? r.GetString() : null, (string?)null)
                : (false, null, Json.String(root, "kind"));
        });
}
