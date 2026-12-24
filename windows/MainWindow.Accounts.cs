using System.Text.Json;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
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
        var label = selected?.Label ?? (_email.Length == 0 ? Words.T("login.no_account") : _email);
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
        var add = new MenuFlyoutItem { Text = Words.T("account.add_more") };
        add.Click += (_, _) => _ = AddAccountAsync();
        AccountMenu.Items.Add(add);
        var manage = new MenuFlyoutItem { Text = Words.T("account.manage") };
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
                Text = $"{account.Email} · {Words.T(account.SavedPassword ? "account.password_saved" : "account.password_unsaved")}"
                    + (account.SavedTotp ? Words.T("totp.stored_note") : ""),
                Style = (Style)RootGrid.Resources["SettingsDescriptionStyle"],
            });
            var id = account.Id;
            var parts = new MenuFlyout
            {
                MenuFlyoutPresenterStyle = (Style)RootGrid.Resources["MenuPresenterStyle"],
                Placement = FlyoutPlacementMode.BottomEdgeAlignedRight,
            };
            AddPart("account.edit", RenameAccountAsync);
            AddPart(account.SavedPassword ? "account.password_change" : "account.password_save", ChangePasswordAsync);
            AddPart(account.SavedTotp ? "totp.key_update" : "totp.generate", ChangeTotpAsync);
            void AddPart(string key, Func<string, Task> change)
            {
                var item = new MenuFlyoutItem { Text = Words.T(key) + "…" };
                item.Click += (_, _) => _ = change(id);
                parts.Items.Add(item);
            }
            var edit = new DropDownButton { Content = Words.T("common.edit"), Flyout = parts, VerticalAlignment = VerticalAlignment.Center };
            AutomationPropertiesName(edit, Words.T("common.edit_named", ("name", account.Label)));
            var remove = new Button { Content = Words.T("common.remove_more"), VerticalAlignment = VerticalAlignment.Center };
            AutomationPropertiesName(remove, Words.T("common.remove_named", ("name", account.Label)));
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

    private void AddAccount_Click(object sender, RoutedEventArgs e) => _ = AddAccountAsync();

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
    /// A locked account's secrets wait for the launch button, and the page says so.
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
            var (unlocked, password, key) = await _secrets.UnlockAsync(account.Id);
            if (!unlocked.IsOk)
            {
                if (unlocked.Result is HelloResult.Unavailable or HelloResult.Lost)
                {
                    // Without a way to read the secrets the account must stay usable: open the fields, fill nothing.
                    _typing = account.Id;
                    FillPassword();
                }
                await ShowSecretResultAsync(unlocked, launching: true);
                return false;
            }
            var code = key is null ? null : PreviewTotp(key);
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

    /// <summary>Says why saved secrets could not be read or changed; a cancel needs no words.</summary>
    private async Task ShowSecretResultAsync(SecretResult result, bool launching = false)
    {
        if (result.Result is HelloResult.Ok or HelloResult.Canceled) return;
        if (result.Result == HelloResult.Failed)
        {
            ShowAccountsError(result.Kind);
            return;
        }
        var lost = result.Result is HelloResult.Lost or HelloResult.Unavailable;
        // Only the settings offer to give the encrypted secrets up.
        var forget = lost && !launching && _accounts.Here.Any(a => a.Sealed);
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = Words.T(forget ? "unlock.forget_title" : "unlock.failed_title"),
            Content = new TextBlock
            {
                MaxWidth = 440,
                TextWrapping = TextWrapping.Wrap,
                Text = Words.T(result.Result switch
                {
                    _ when forget => "unlock.forget",
                    HelloResult.Lost => "unlock.lost",
                    HelloResult.Unavailable when launching => "unlock.unavailable",
                    HelloResult.Unavailable => "unlock.unavailable_short",
                    _ => "unlock.busy",
                }),
            },
            PrimaryButtonText = forget ? Words.T("unlock.forget_confirm") : "",
            CloseButtonText = Words.T(forget ? "common.cancel" : "common.ok"),
            DefaultButton = ContentDialogButton.Close,
        };
        if (await ShowAsync(dialog) != ContentDialogResult.Primary) return;
        await ShowSecretResultAsync(await _secrets.ForgetSealedAsync());
        RenderAccounts();
        RenderUnlock();
        FillPage();
    }

    /// <summary>Set while the switch is moved by code, so Toggled does not save it back.</summary>
    private bool _renderingUnlock;

    /// <summary>The 登入 card: off and greyed out where Windows Hello is not set up.</summary>
    private async void RenderUnlock()
    {
        _renderingUnlock = true;
        UnlockSwitch.IsOn = _accounts.UnlockFirst;
        _renderingUnlock = false;
        var available = await HelloKey.IsAvailableAsync();
        // Already on stays switchable, so it can be turned off after Windows Hello goes away.
        UnlockSwitch.IsEnabled = available || _accounts.UnlockFirst;
        UnlockDescription.Text = Words.T(available ? "unlock.about" : "unlock.not_set");
    }

    private async void UnlockSwitch_Toggled(object sender, RoutedEventArgs e)
    {
        if (_renderingUnlock || UnlockSwitch.IsOn == _accounts.UnlockFirst) return;
        UnlockSwitch.IsEnabled = false;
        var result = await _secrets.SetUnlockFirstAsync(UnlockSwitch.IsOn);
        RenderUnlock();
        await ShowSecretResultAsync(result);
        // Clears a filled password when turned on, fills it back when turned off.
        FillPage();
    }

    /// <summary>The core's code for a key not saved yet; null when it is no usable key.</summary>
    private static OneTimeCode? PreviewTotp(string key) => OneTimeCode.Parse(CoreBridge.SecretJson(Json.Object(w =>
    {
        w.WriteString("op", "preview");
        w.WriteString("value", key);
    }))).Code;

    /// <summary>新增帳號. A password filled in is saved; an empty one is not.</summary>
    private async Task AddAccountAsync()
    {
        var name = NameBox("");
        var email = EmailBox(_accounts.Selected is null ? _email : "");
        var password = new PasswordBox { Header = Words.T("account.password_optional"), Description = Note(Words.T("account.password_hint")) };
        var totp = new ToggleSwitch { Header = Words.T("totp.enable"), OnContent = "", OffContent = "" };
        var key = new TotpKeyField(Words.T("totp.key"));
        var dialog = AccountDialog(
            Words.T("account.add"), Words.T("common.add"), name, email, password, totp, Note(Words.T("totp.off_about")), key.Panel);
        key.TickIn(dialog);
        void Check()
        {
            key.Panel.Visibility = totp.IsOn ? Visibility.Visible : Visibility.Collapsed;
            dialog.IsPrimaryButtonEnabled = email.Text.Contains('@') && (!totp.IsOn || key.Usable is not null);
        }
        Check();
        // Turning it on asks first. Only one ContentDialog can be open, so this one steps aside
        // for the risk dialog and comes back with everything typed so far.
        var accepted = false;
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
        key.Changed += Check;
        ContentDialogResult? result;
        while (true)
        {
            result = await ShowAsync(dialog);
            if (!askRisk) break;
            askRisk = false;
            accepted = await ConfirmTotpRiskAsync();
            totp.IsOn = accepted;
        }
        if (result != ContentDialogResult.Primary) return;

        if (_accounts.Add(name.Text, email.Text) is not { } account)
        {
            ShowAccountsError("save");
            return;
        }
        RenderAccounts();
        if (password.Password.Length > 0) await StoreSecretAsync(account.Id, "password", password.Password);
        if (totp.IsOn && key.Usable is { } usable) await StoreSecretAsync(account.Id, "totp", usable);
        if (_accounts.Selected?.Id == account.Id) FillPage();
    }

    private async Task RenameAccountAsync(string id)
    {
        if (_accounts.Find(id) is not { } account) return;
        var name = NameBox(account.Name);
        var email = EmailBox(account.Email);
        var dialog = AccountDialog(Words.T("account.edit"), Words.T("common.save"), name, email);
        email.TextChanged += (_, _) => dialog.IsPrimaryButtonEnabled = email.Text.Contains('@');
        if (await ShowAsync(dialog) != ContentDialogResult.Primary) return;
        if (!_accounts.Edit(id, name.Text, email.Text))
        {
            ShowAccountsError("save");
            return;
        }
        RenderAccounts();
        if (_accounts.Selected?.Id == id) FillPage();
    }

    /// <summary>更改密碼 or 儲存密碼; it can also forget the saved one.</summary>
    private async Task ChangePasswordAsync(string id)
    {
        if (_accounts.Find(id) is not { } account) return;
        var password = new PasswordBox
        {
            Header = Words.T(account.SavedPassword ? "account.password_new" : "account.password"),
            Description = Note(Words.T(
                account.SavedPassword ? "account.password_change_about" : "account.password_autofill")),
        };
        var dialog = AccountDialog(
            Words.T(account.SavedPassword ? "account.password_change" : "account.password_save"), Words.T("common.save"), password);
        if (account.SavedPassword) dialog.SecondaryButtonText = Words.T("account.password_remove");
        dialog.IsPrimaryButtonEnabled = false;
        password.PasswordChanged += (_, _) => dialog.IsPrimaryButtonEnabled = password.Password.Length > 0;
        await StoreAnswerAsync(id, "password", await ShowAsync(dialog), password.Password);
    }

    /// <summary>Updates the saved key, or explains the risk before taking a first one; it can also forget it.</summary>
    private async Task ChangeTotpAsync(string id)
    {
        if (_accounts.Find(id) is not { } account) return;
        if (!account.SavedTotp && !await ConfirmTotpRiskAsync()) return;
        var key = new TotpKeyField(Words.T(account.SavedTotp ? "totp.key_new" : "totp.key"));
        var dialog = AccountDialog(
            Words.T(account.SavedTotp ? "totp.key_update" : "totp.generate"), Words.T("common.save"), key.Panel);
        key.TickIn(dialog);
        if (account.SavedTotp) dialog.SecondaryButtonText = Words.T("totp.key_remove");
        dialog.IsPrimaryButtonEnabled = false;
        key.Changed += () => dialog.IsPrimaryButtonEnabled = key.Usable is not null;
        await StoreAnswerAsync(id, "totp", await ShowAsync(dialog), key.Usable);
    }

    /// <summary>儲存 stores the value, the second button forgets the saved one, 取消 changes nothing.</summary>
    private async Task StoreAnswerAsync(string id, string secret, ContentDialogResult? answer, string? value)
    {
        if (answer is not (ContentDialogResult.Primary or ContentDialogResult.Secondary)) return;
        await StoreSecretAsync(id, secret, answer == ContentDialogResult.Primary ? value : null);
        if (_accounts.Selected?.Id == id) FillPage();
    }

    private static TextBox NameBox(string text) => new() { Header = Words.T("account.name_optional"), MaxLength = 32, Text = text };

    private static TextBox EmailBox(string text) => new()
    {
        Header = Words.T("account.email"),
        InputScope = new InputScope { Names = { new InputScopeName(InputScopeNameValue.EmailSmtpAddress) } },
        Text = text,
    };

    /// <summary>A plain string as a box's Description is cut off instead of wrapped.</summary>
    private static TextBlock Note(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };

    private ContentDialog AccountDialog(string title, string confirm, params UIElement[] fields)
    {
        var content = new StackPanel { Spacing = 12, MinWidth = 320 };
        foreach (var field in fields) content.Children.Add(field);
        return new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = title,
            Content = new ScrollViewer { Content = content },
            PrimaryButtonText = confirm,
            CloseButtonText = Words.T("common.cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
    }

    private Task<ContentDialogResult?> ShowAsync(ContentDialog dialog)
    {
        // A dialog is outside RootGrid; without this Japanese is drawn in the Chinese font.
        dialog.Language = Words.Language;
        return _dialogs.ShowAsync(() => dialog.ShowAsync().AsTask());
    }

    /// <summary>The key field, with the code it gives now to compare with the phone's.</summary>
    private sealed class TotpKeyField
    {
        private readonly DispatcherQueueTimer _tick;
        private readonly PasswordBox _key;
        private readonly TextBlock _preview = new() { TextWrapping = TextWrapping.Wrap };

        public TotpKeyField(string header)
        {
            _key = new PasswordBox { Header = header };
            Panel = new StackPanel { Spacing = 8, Children = { _key, _preview } };
            _key.PasswordChanged += (_, _) =>
            {
                Render();
                Changed?.Invoke();
            };
            _tick = Panel.DispatcherQueue.CreateTimer();
            _tick.Interval = TimeSpan.FromSeconds(1);
            _tick.Tick += (_, _) => Render();
        }

        /// <summary>The code changes every 30 seconds while the dialog is open.</summary>
        public void TickIn(ContentDialog dialog)
        {
            dialog.Opened += (_, _) => _tick.Start();
            dialog.Closed += (_, _) => _tick.Stop();
        }

        public StackPanel Panel { get; }

        /// <summary>What was typed, once the core can read it as a key.</summary>
        public string? Usable { get; private set; }

        public event Action? Changed;

        private void Render()
        {
            var typed = _key.Password;
            var code = typed.Trim().Length == 0 ? null : PreviewTotp(typed);
            Usable = code is null ? null : typed;
            _preview.Text = typed.Trim().Length == 0 ? ""
                : code is null ? Words.T("totp.key_bad")
                : $"{Words.T("login.otp_ready")}\n{code.Spaced}\n{Words.T("totp.compare")}";
        }
    }

    /// <summary>What keeping the key here gives up; 開啟 stays disabled until 我了解風險 is checked.</summary>
    private async Task<bool> ConfirmTotpRiskAsync()
    {
        var understood = new CheckBox { Content = Words.T("totp.understood") };
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = Words.T("totp.enable_title"),
            Content = new StackPanel
            {
                Spacing = 12,
                MaxWidth = 440,
                Children =
                {
                    new TextBlock
                    {
                        TextWrapping = TextWrapping.Wrap,
                        Text = Words.T("totp.risk"),
                    },
                    new TextBlock
                    {
                        TextWrapping = TextWrapping.Wrap,
                        Text = Words.T("totp.risk_advice"),
                    },
                    understood,
                },
            },
            PrimaryButtonText = Words.T("common.turn_on"),
            CloseButtonText = Words.T("common.cancel"),
            DefaultButton = ContentDialogButton.Close,
            IsPrimaryButtonEnabled = false,
        };
        understood.Click += (_, _) => dialog.IsPrimaryButtonEnabled = understood.IsChecked == true;
        return await ShowAsync(dialog) == ContentDialogResult.Primary;
    }

    private async Task RemoveAccountAsync(string id)
    {
        if (_accounts.Find(id) is not { } account) return;
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            RequestedTheme = RootGrid.ActualTheme,
            Title = Words.T("account.remove_title"),
            Content = Words.T(
                account.SavedTotp ? "account.remove_password_totp" : "account.remove_password", ("name", account.Label)),
            PrimaryButtonText = Words.T("common.remove"),
            CloseButtonText = Words.T("common.cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        if (await ShowAsync(dialog) != ContentDialogResult.Primary) return;
        if (!_accounts.Remove(id))
        {
            ShowAccountsError("save");
            return;
        }
        RenderAccounts();
        await ShowSecretResultAsync(await _secrets.DeleteAsync(account));
    }

    /// <summary>Saves a secret, or forgets the saved one for null, and records which it is.</summary>
    private async Task StoreSecretAsync(string id, string secret, string? value)
    {
        await ShowSecretResultAsync(await _secrets.StoreAsync(id, secret, value));
        RenderAccounts();
    }

    private Message? _accountsError;

    private void ShowAccountsError(string? kind)
    {
        _accountsError = Message.Key(kind switch
        {
            "save" => "settings.save_unwritable",
            "unavailable" => "secrets.missing",
            _ => "secrets.denied",
        });
        AccountsErrorBar.Message = _accountsError.Shown;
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
