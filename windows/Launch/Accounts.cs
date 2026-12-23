using System.Text.Json;
using System.Text.Json.Nodes;

namespace Aetheryte.Windows;

/// <summary>
/// A saved game account; its password and one-time password key, if saved, are in the Credential
/// Manager, both encrypted with the Windows Hello key when <see cref="Sealed"/>.
/// </summary>
internal sealed record Account(string Id, string Region, string Name, string Email, bool SavedPassword, bool SavedTotp = false, bool Sealed = false)
{
    /// <summary>What the account menu shows: the name, else the email.</summary>
    public string Label => string.IsNullOrWhiteSpace(Name) ? Email : Name;
}

/// <summary>
/// The accounts in config.json's <c>accounts</c> list, and which one this region picked last
/// (<c>regions.&lt;code&gt;.account</c>). Secrets never pass through here.
/// </summary>
internal sealed class AccountList(ISettingsStore root, ISettingsStore region, string regionCode)
{
    private const string AccountsKey = "accounts";
    private const string SelectedKey = "account";
    private const string UnlockKey = "unlockBeforeLogin";

    private List<Account> All() => (root.GetNode(AccountsKey) as JsonArray ?? [])
        .OfType<JsonObject>()
        .Select(o => new Account(
            Text(o, "id"), Text(o, "region"), Text(o, "name"), Text(o, "email"),
            Flag(o, "savedPassword"), Flag(o, "savedTotp"), Flag(o, "sealed")))
        .Where(a => a.Id.Length > 0)
        .ToList();

    private static bool Flag(JsonObject o, string key) => Flag(o[key]);

    private static bool Flag(JsonNode? node) => node is JsonValue v && v.TryGetValue<bool>(out var on) && on;

    private static string Text(JsonObject o, string key) =>
        o[key] is JsonValue v && v.TryGetValue<string>(out var text) ? text : "";

    private bool Save(List<Account> accounts) => root.SetNode(AccountsKey, new JsonArray([.. accounts.Select(a => new JsonObject
    {
        ["id"] = a.Id,
        ["region"] = a.Region,
        ["name"] = a.Name,
        ["email"] = a.Email,
        ["savedPassword"] = a.SavedPassword,
        ["savedTotp"] = a.SavedTotp,
        ["sealed"] = a.Sealed,
    })]));

    /// <summary>This region's accounts, in the order they were added.</summary>
    public IReadOnlyList<Account> Here => [.. All().Where(a => a.Region == regionCode)];

    public Account? Find(string id) => Here.FirstOrDefault(a => a.Id == id);

    /// <summary>The account picked last, if it still exists.</summary>
    public Account? Selected => region.GetString(SelectedKey) is { } id ? Find(id) : null;

    public bool Select(string id) => Find(id) is not null && region.SetString(SelectedKey, id);

    /// <summary>Launcher-wide: saved secrets fill in only after Windows Hello, when login is pressed.</summary>
    public bool UnlockFirst => Flag(root.GetNode(UnlockKey));

    public bool SetUnlockFirst(bool on) => root.SetNode(UnlockKey, JsonValue.Create(on));

    /// <summary>Unlocking is on and the account saved all it needs to log in once unlocked.</summary>
    public bool Locks(Account account) => UnlockFirst && account.SavedPassword && account.SavedTotp;

    /// <summary>Adds and picks a new account; null when it could not be saved.</summary>
    public Account? Add(string name, string email)
    {
        var account = new Account(Guid.NewGuid().ToString(), regionCode, name.Trim(), email.Trim(), false);
        var all = All();
        all.Add(account);
        if (!Save(all)) return null;
        region.SetString(SelectedKey, account.Id);
        return account;
    }

    /// <summary>Picks this email's account; when there is none, adds one holding only the email.</summary>
    public bool Remember(string email)
    {
        email = email.Trim();
        if (email.Length == 0) return false;
        var known = Here.FirstOrDefault(a => string.Equals(a.Email, email, StringComparison.OrdinalIgnoreCase));
        return known is null ? Add("", email) is not null : Select(known.Id);
    }

    public bool Edit(string id, string name, string email) =>
        Update(id, a => a with { Name = name.Trim(), Email = email.Trim() });

    public bool SetSavedPassword(string id, bool saved) => Update(id, a => a with { SavedPassword = saved });

    public bool SetSavedTotp(string id, bool saved) => Update(id, a => a with { SavedTotp = saved });

    public bool SetSealed(string id, bool on) => Update(id, a => a with { Sealed = on });

    private bool Update(string id, Func<Account, Account> change)
    {
        var all = All();
        var index = all.FindIndex(a => a.Id == id && a.Region == regionCode);
        if (index < 0) return false;
        all[index] = change(all[index]);
        return Save(all);
    }

    /// <summary>Removing the picked account picks none.</summary>
    public bool Remove(string id)
    {
        var all = All();
        if (all.RemoveAll(a => a.Id == id && a.Region == regionCode) == 0 || !Save(all)) return false;
        if (region.GetString(SelectedKey) == id) region.SetString(SelectedKey, null);
        return true;
    }
}

/// <summary>A one-time password from the core and when it expires, in Unix milliseconds.</summary>
internal sealed record OneTimeCode(string Code, long ExpiresAt)
{
    /// <summary>Spaced as authenticators show it, to compare at a glance.</summary>
    public string Spaced => Code.Length == 6 ? $"{Code[..3]} {Code[3..]}" : Code;

    /// <summary>Only before a login is sent may the page want a fresh code.</summary>
    public static bool Wanted(LaunchPhase phase) =>
        phase is not (LaunchPhase.LoggingIn or LaunchPhase.GameRunning or LaunchPhase.Conflict);

    /// <summary>A <c>code</c> or <c>preview</c> reply: (ok, the code or null, the failure kind).</summary>
    public static (bool Ok, OneTimeCode? Code, string? Kind) Parse(string replyJson)
    {
        using var doc = JsonDocument.Parse(replyJson);
        var root = doc.RootElement;
        if (!Json.IsOk(root)) return (false, null, Json.String(root, "kind"));
        if (!root.TryGetProperty("result", out var result) || result.ValueKind != JsonValueKind.Object)
            return (true, null, null);
        return Json.String(result, "code") is { } code
            ? (true, new OneTimeCode(code, Json.Long(result, "expiresAt")), null)
            : (false, null, "failed");
    }
}
