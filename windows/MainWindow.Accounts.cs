using System.Text.Json;
using global::Windows.Security.Credentials.UI;
using Microsoft.UI.Dispatching;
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
                Text = $"{account.Email} · {(account.SavedPassword ? "已儲存密碼" : "未儲存密碼")}"
                    + (account.SavedTotp ? " · 一次性密碼存在這台電腦" : ""),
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

    /// <summary>Sends the picked account's email and clears the rest, then fills its saved secrets once read.</summary>
    private void FillPage()
    {
        _typing = null;
        if (_accounts.Selected is not { } account || _controller.Phase != LaunchPhase.Ready) return;
        PostToPage(Json.Object(w =>
        {
            w.WriteString("type", "prefill");
            w.WriteString("email", account.Email);
            w.WriteString("password", "");
            w.WriteString("otp", "");
            w.WriteNull("otpExpiresAt");
        }));
        FillPassword();
    }

    private void PostPrefill(string email, string password) => PostToPage(Json.Object(w =>
    {
        w.WriteString("type", "prefill");
        w.WriteString("email", email);
        w.WriteString("password", password);
    }));

    /// <summary>
    /// The Credential Manager is read off the UI thread; the page only gets it while still waiting.
    /// A locked account's secrets wait for 啟動遊戲, and the page says so.
    /// </summary>
    private async void FillPassword()
    {
        var generation = ++_passwordGeneration;
        var locked = _accounts.Selected is { } selected && _accounts.Locks(selected);
        PostToPage(Json.Object(w =>
        {
            w.WriteString("type", "prefill");
            w.WriteBoolean("pending", WaitsForUnlock());
        }));
        RenderLaunchButton();
        FillTotp();
        if (locked || _accounts.Selected is not { SavedPassword: true } account) return;
        var (ok, password, kind) = await SecretAsync("get", account.Id, "password", null);
        if (!ok)
        {
            ShowAccountsError(kind);
            return;
        }
        if (password is null || generation != _passwordGeneration || _accounts.Selected?.Id != account.Id
            || _controller.Phase != LaunchPhase.Ready) return;
        PostPrefill(account.Email, password);
    }

    /// <summary>Bumped by every password fill, so a read that a later lock or pick overtook is dropped.</summary>
    private int _passwordGeneration;

    /// <summary>Bumped by every read, so only the latest refresh timer fills the page.</summary>
    private int _totpGeneration;
    private DispatcherQueueTimer? _totpTimer;

    /// <summary>Fills the picked account's current code, then reads the next one when it expires.</summary>
    private async void FillTotp()
    {
        var generation = ++_totpGeneration;
        _totpTimer?.Stop();
        if (_accounts.Selected is not { SavedTotp: true } account || _accounts.Locks(account)) return;
        var (ok, code, kind) = await ReadTotpAsync(account.Id);
        if (!ok)
        {
            ShowAccountsError(kind);
            return;
        }
        if (code is null || generation != _totpGeneration || _accounts.Selected?.Id != account.Id
            || !OneTimeCode.Wanted(_controller.Phase)) return;
        PostToPage(Json.Object(w =>
        {
            w.WriteString("type", "prefill");
            w.WriteString("otp", code.Code);
            w.WriteNumber("otpExpiresAt", code.ExpiresAt);
        }));
        _totpTimer ??= DispatcherQueue.CreateTimer();
        _totpTimer.IsRepeating = false;
        _totpTimer.Tick -= TotpTimer_Tick;
        _totpTimer.Tick += TotpTimer_Tick;
        // A little past the end of the step, so the clock has surely moved on.
        var wait = code.ExpiresAt - DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 250;
        _totpTimer.Interval = TimeSpan.FromMilliseconds(Math.Max(250, wait));
        _totpTimer.Start();
    }

    private void TotpTimer_Tick(DispatcherQueueTimer sender, object args) => FillTotp();

    private static Task<(bool Ok, OneTimeCode? Code, string? Kind)> ReadTotpAsync(string id) =>
        Task.Run(() => OneTimeCode.Parse(CoreBridge.SecretJson(Json.Object(w =>
        {
            w.WriteString("op", "code");
            w.WriteString("account", id);
        }))));

    /// <summary>Windows Hello's prompt is up; another press must not open a second one.</summary>
    private bool _unlocking;

    /// <summary>
    /// The locked account whose fields were opened because Windows Hello cannot be used: its saved
    /// secrets stay unread and what is typed is sent. Picking an account or the setting resets it.
    /// </summary>
    private string? _typing;

    /// <summary>The picked account's fields stay locked until Windows Hello unlocks them.</summary>
    private bool WaitsForUnlock() =>
        _accounts.Selected is { } account && _accounts.Locks(account) && _typing != account.Id;

    /// <summary>
    /// Login for a locked account: Windows Hello first, then the saved password and code go to the
    /// page. True when the login may go on; false leaves the page as it is.
    /// </summary>
    private async Task<bool> UnlockForLaunchAsync()
    {
        if (_accounts.Selected is not { } account || !_accounts.Locks(account) || _typing == account.Id) return true;
        if (_unlocking) return false;
        _unlocking = true;
        try
        {
            var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(this);
            var result = await UserConsentVerifierInterop.RequestVerificationForWindowAsync(
                hwnd, $"填入「{account.Label}」儲存的密碼並登入");
            if (result != UserConsentVerificationResult.Verified)
            {
                if (result is UserConsentVerificationResult.DeviceNotPresent
                    or UserConsentVerificationResult.NotConfiguredForUser
                    or UserConsentVerificationResult.DisabledByPolicy)
                {
                    // Without Windows Hello the account must stay usable: open the fields, fill nothing.
                    _typing = account.Id;
                    FillPassword();
                }
                if (result != UserConsentVerificationResult.Canceled) await ShowUnlockFailedAsync(result);
                return false;
            }
            string? password = null;
            if (account.SavedPassword)
            {
                var (ok, value, kind) = await SecretAsync("get", account.Id, "password", null);
                if (!ok)
                {
                    ShowAccountsError(kind);
                    return false;
                }
                password = value;
            }
            OneTimeCode? code = null;
            if (account.SavedTotp)
            {
                var (ok, value, kind) = await ReadTotpAsync(account.Id);
                if (!ok)
                {
                    ShowAccountsError(kind);
                    return false;
                }
                code = value;
            }
            // The prompt can stay up a while; by then another account or no login may be wanted.
            if (_accounts.Selected?.Id != account.Id || _controller.Phase != LaunchPhase.Ready) return false;
            PostToPage(Json.Object(w =>
            {
                w.WriteString("type", "prefill");
                if (password is not null) w.WriteString("password", password);
                if (code is not null)
                {
                    w.WriteString("otp", code.Code);
                    w.WriteNumber("otpExpiresAt", code.ExpiresAt);
                }
            }));
            return true;
        }
        finally
        {
            _unlocking = false;
        }
    }

    /// <summary>Windows Hello said no for a reason other than a cancel; nothing was filled in.</summary>
    private async Task ShowUnlockFailedAsync(UserConsentVerificationResult result)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = "無法用 Windows Hello 確認",
            Content = new TextBlock
            {
                MaxWidth = 440,
                TextWrapping = TextWrapping.Wrap,
                Text = result switch
                {
                    UserConsentVerificationResult.DeviceNotPresent
                        or UserConsentVerificationResult.NotConfiguredForUser
                        or UserConsentVerificationResult.DisabledByPolicy =>
                        "這台電腦現在無法使用 Windows Hello，所以沒有填入儲存的密碼和一次性密碼。"
                            + "欄位已經解鎖，請自己輸入後再按啟動遊戲。"
                            + "到 Windows 設定的「帳戶 > 登入選項」設定 Windows Hello 後，就能恢復自動填入。",
                    UserConsentVerificationResult.RetriesExhausted => "嘗試太多次，請稍後再試。",
                    _ => "Windows Hello 正在忙，請稍後再試。",
                },
            },
            CloseButtonText = "確定",
        };
        await _dialogs.ShowAsync(() => dialog.ShowAsync().AsTask());
    }

    /// <summary>Set while the switch is moved by code, so Toggled does not save it back.</summary>
    private bool _renderingUnlock;

    /// <summary>The 登入 card: off and greyed out where Windows Hello is not set up.</summary>
    private async void RenderUnlock()
    {
        _renderingUnlock = true;
        UnlockSwitch.IsOn = _accounts.UnlockFirst;
        _renderingUnlock = false;
        var available = await UserConsentVerifier.CheckAvailabilityAsync() == UserConsentVerifierAvailability.Available;
        // Already on stays switchable, so it can be turned off after Windows Hello goes away.
        UnlockSwitch.IsEnabled = available || _accounts.UnlockFirst;
        UnlockDescription.Text = available
            ? "用在同時儲存了密碼和一次性密碼的帳號：登入欄位會鎖住，按啟動遊戲並確認是你本人後，自動填入並直接登入。"
            : "這台電腦還沒設定 Windows Hello，到 Windows 設定的「帳戶 > 登入選項」設定後就能使用。";
    }

    private void UnlockSwitch_Toggled(object sender, RoutedEventArgs e)
    {
        if (_renderingUnlock || UnlockSwitch.IsOn == _accounts.UnlockFirst) return;
        if (!_accounts.SetUnlockFirst(UnlockSwitch.IsOn))
        {
            ShowAccountsError("save");
            RenderUnlock();
            return;
        }
        // Clears a filled password when turned on, fills it back when turned off.
        FillPage();
    }

    /// <summary>The core's code for a key not saved yet; null when it is no usable key.</summary>
    private static OneTimeCode? PreviewTotp(string key) => OneTimeCode.Parse(CoreBridge.SecretJson(Json.Object(w =>
    {
        w.WriteString("op", "preview");
        w.WriteString("value", key);
    }))).Code;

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

        var totpSaved = account?.SavedTotp == true;
        var totp = new ToggleSwitch { Header = "讓 Aetheryte 產生一次性密碼", IsOn = totpSaved, OnContent = "密碼和一次性密碼都存在這台電腦", OffContent = "關閉（預設）" };
        var key = new PasswordBox { Header = totpSaved ? "新金鑰（留空表示不變更）" : "金鑰（otpauth:// 連結或 Base32）" };
        var preview = new TextBlock { TextWrapping = TextWrapping.Wrap };
        var otpPanel = new StackPanel { Spacing = 8, Children = { key, preview } };
        var content = new StackPanel { Spacing = 12, MinWidth = 320, Children = { name, email, remember, password, totp, otpPanel } };
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = account is null ? "新增帳號" : "編輯帳號",
            Content = new ScrollViewer { Content = content },
            PrimaryButtonText = account is null ? "新增" : "儲存",
            CloseButtonText = "取消",
            DefaultButton = ContentDialogButton.Primary,
        };
        string? usableKey = null;
        void Check()
        {
            otpPanel.Visibility = totp.IsOn ? Visibility.Visible : Visibility.Collapsed;
            var code = key.Password.Trim().Length == 0 ? null : PreviewTotp(key.Password);
            usableKey = code is null ? null : key.Password;
            preview.Text = key.Password.Trim().Length == 0 ? ""
                : code is null ? "看不懂這個金鑰。請貼上 otpauth:// 連結或 Base32 金鑰。"
                : $"目前的一次性密碼：{code.Spaced}　跟手機上的一樣嗎？";
            var otpOk = !totp.IsOn || usableKey is not null || totpSaved && key.Password.Length == 0;
            dialog.IsPrimaryButtonEnabled = email.Text.Contains('@') && otpOk;
        }
        Check();
        // Turning it on asks first. Only one ContentDialog can be open, so this one steps aside
        // for the risk dialog and comes back with everything typed so far.
        var accepted = totpSaved;
        var askRisk = false;
        totp.Toggled += (_, _) =>
        {
            if (totp.IsOn && !accepted)
            {
                askRisk = true;
                dialog.Hide();
            }
            Check();
        };
        email.TextChanged += (_, _) => Check();
        key.PasswordChanged += (_, _) => Check();
        // The code changes every 30 seconds while the dialog is open.
        var tick = DispatcherQueue.CreateTimer();
        tick.Interval = TimeSpan.FromSeconds(1);
        tick.Tick += (_, _) => Check();
        tick.Start();
        ContentDialogResult? result;
        while (true)
        {
            result = await _dialogs.ShowAsync(() => dialog.ShowAsync().AsTask());
            if (!askRisk) break;
            askRisk = false;
            accepted = await ConfirmTotpRiskAsync();
            totp.IsOn = accepted;
        }
        tick.Stop();
        if (result != ContentDialogResult.Primary) return;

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
        if (remember.IsOn && password.Password.Length > 0) await StoreSecretAsync(account.Id, "password", password.Password);
        else if (!remember.IsOn && saved) await StoreSecretAsync(account.Id, "password", null);
        if (totp.IsOn && usableKey is not null) await StoreSecretAsync(account.Id, "totp", usableKey);
        else if (!totp.IsOn && totpSaved) await StoreSecretAsync(account.Id, "totp", null);
        if (_accounts.Selected?.Id == account.Id) FillPage();
    }

    /// <summary>What keeping the key here gives up; 開啟 stays disabled until 我了解風險 is checked.</summary>
    private async Task<bool> ConfirmTotpRiskAsync()
    {
        var understood = new CheckBox { Content = "我了解風險" };
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = "讓 Aetheryte 產生一次性密碼？",
            Content = new StackPanel
            {
                Spacing = 12,
                MaxWidth = 440,
                Children =
                {
                    new TextBlock
                    {
                        TextWrapping = TextWrapping.Wrap,
                        Text = "一次性密碼原本在你的手機上，是登入的第二道關卡。開啟後，密碼和一次性密碼都會存在這台電腦。"
                            + "能使用這台電腦帳號的人，就能直接登入你的遊戲帳號。",
                    },
                    new TextBlock
                    {
                        TextWrapping = TextWrapping.Wrap,
                        Text = "只在你自己使用、有開機密碼的電腦上開啟。手機上的驗證器請保留，換電腦或重灌時還需要它。",
                    },
                    understood,
                },
            },
            PrimaryButtonText = "開啟",
            CloseButtonText = "取消",
            DefaultButton = ContentDialogButton.Close,
            IsPrimaryButtonEnabled = false,
        };
        understood.Click += (_, _) => dialog.IsPrimaryButtonEnabled = understood.IsChecked == true;
        return await _dialogs.ShowAsync(() => dialog.ShowAsync().AsTask()) == ContentDialogResult.Primary;
    }

    private async Task RemoveAccountAsync(string id)
    {
        if (_accounts.Find(id) is not { } account) return;
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = "移除帳號？",
            Content = $"「{account.Label}」和它儲存的{(account.SavedTotp ? "密碼、一次性密碼金鑰" : "密碼")}都會從這台電腦移除。",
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
        foreach (var (saved, secret) in new[] { (account.SavedPassword, "password"), (account.SavedTotp, "totp") })
        {
            if (!saved) continue;
            var (ok, _, kind) = await SecretAsync("delete", id, secret, null);
            if (!ok) ShowAccountsError(kind);
        }
    }

    /// <summary>Saves a secret, or forgets the saved one for null, and records which it is.</summary>
    private async Task StoreSecretAsync(string id, string secret, string? value)
    {
        var (ok, _, kind) = await SecretAsync(value is null ? "delete" : "set", id, secret, value);
        if (ok && secret == "totp") _accounts.SetSavedTotp(id, value is not null);
        else if (ok) _accounts.SetSavedPassword(id, value is not null);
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
    private static Task<(bool Ok, string? Value, string? Kind)> SecretAsync(string op, string id, string secret, string? value) =>
        Task.Run(() =>
        {
            var request = Json.Object(w =>
            {
                w.WriteString("op", op);
                w.WriteString("account", id);
                w.WriteString("kind", secret);
                if (value is not null) w.WriteString("value", value);
            });
            using var doc = JsonDocument.Parse(CoreBridge.SecretJson(request));
            var root = doc.RootElement;
            return root.TryGetProperty("ok", out var ok) && ok.ValueKind == JsonValueKind.True
                ? (true, root.TryGetProperty("result", out var r) && r.ValueKind == JsonValueKind.String ? r.GetString() : null, (string?)null)
                : (false, null, Json.String(root, "kind"));
        });
}
