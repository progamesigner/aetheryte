using System.Text.Json.Nodes;

namespace Aetheryte.Windows;

/// <summary>A saved game account; its password, if saved, is in the Credential Manager.</summary>
internal sealed record Account(string Id, string Region, string Name, string Email, bool SavedPassword)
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

    private List<Account> All() => (root.GetNode(AccountsKey) as JsonArray ?? [])
        .OfType<JsonObject>()
        .Select(o => new Account(
            Text(o, "id"), Text(o, "region"), Text(o, "name"), Text(o, "email"),
            o["savedPassword"] is JsonValue v && v.TryGetValue<bool>(out var saved) && saved))
        .Where(a => a.Id.Length > 0)
        .ToList();

    private static string Text(JsonObject o, string key) =>
        o[key] is JsonValue v && v.TryGetValue<string>(out var text) ? text : "";

    private bool Save(List<Account> accounts) => root.SetNode(AccountsKey, new JsonArray([.. accounts.Select(a => new JsonObject
    {
        ["id"] = a.Id,
        ["region"] = a.Region,
        ["name"] = a.Name,
        ["email"] = a.Email,
        ["savedPassword"] = a.SavedPassword,
    })]));

    /// <summary>This region's accounts, in the order they were added.</summary>
    public IReadOnlyList<Account> Here => [.. All().Where(a => a.Region == regionCode)];

    public Account? Find(string id) => Here.FirstOrDefault(a => a.Id == id);

    /// <summary>The account picked last, if it still exists.</summary>
    public Account? Selected => region.GetString(SelectedKey) is { } id ? Find(id) : null;

    public bool Select(string id) => Find(id) is not null && region.SetString(SelectedKey, id);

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

    public bool Edit(string id, string name, string email) =>
        Update(id, a => a with { Name = name.Trim(), Email = email.Trim() });

    public bool SetSavedPassword(string id, bool saved) => Update(id, a => a with { SavedPassword = saved });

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
