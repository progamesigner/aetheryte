using System.Text.Json.Nodes;
using Xunit;

namespace Aetheryte.Windows.Tests;

public sealed class AccountsTests
{
    [Fact]
    public void MovesPre040SettingsUnderTaiwanOnce()
    {
        var root = new MemorySettings();
        root.SetString("gameDir", @"C:\Game");
        root.SetString("profile", "main");
        root.SetString("theme", "dark");
        RegionSettings.MoveLegacy(root);

        var taiwan = new RegionSettings(root, RegionSettings.Taiwan);
        Assert.Equal(@"C:\Game", taiwan.GetString(LaunchController.GameDirKey));
        Assert.Equal("main", taiwan.GetString(LaunchController.ProfileKey));
        Assert.Null(root.GetString("gameDir"));
        Assert.Null(root.GetString("profile"));
        Assert.Equal("dark", root.GetString("theme"));

        // Something written at the top again later never overrides Taiwan's own settings.
        root.SetString("gameDir", @"D:\Other");
        RegionSettings.MoveLegacy(root);
        Assert.Equal(@"C:\Game", taiwan.GetString(LaunchController.GameDirKey));
    }

    [Fact]
    public void RegionsKeepTheirOwnSettings()
    {
        var root = new MemorySettings();
        var taiwan = new RegionSettings(root, "tw");
        var global = new RegionSettings(root, "global");
        taiwan.SetString("gameDir", "a");
        global.SetString("gameDir", "b");
        taiwan.SetString("gameDir", null);
        Assert.Null(taiwan.GetString("gameDir"));
        Assert.Equal("b", global.GetString("gameDir"));
        Assert.Equal("""{"tw":{},"global":{"gameDir":"b"}}""", root.GetNode("regions")!.ToJsonString());
    }

    [Fact]
    public void AddsEditsPicksAndRemovesAccountsWithinTheRegion()
    {
        var root = new MemorySettings();
        var list = new AccountList(root, new RegionSettings(root, "tw"), "tw");
        var main = list.Add(" 主帳號 ", "a@example.com ")!;
        var alt = list.Add("", "b@example.com")!;
        Assert.Equal("主帳號", main.Label);
        Assert.Equal("b@example.com", list.Selected!.Label);

        Assert.True(list.Edit(main.Id, "", "new@example.com"));
        Assert.True(list.SetSavedPassword(main.Id, true));
        Assert.Equal(new Account(main.Id, "tw", "", "new@example.com", true), list.Find(main.Id));
        Assert.True(list.Select(main.Id));
        Assert.False(list.Select("missing"));

        // Another region's account is neither listed nor touched here.
        var accounts = (JsonArray)root.GetNode("accounts")!;
        accounts.Add(new JsonObject { ["id"] = "g", ["region"] = "global", ["email"] = "g@example.com" });
        root.SetNode("accounts", accounts);
        Assert.Equal(2, list.Here.Count);
        Assert.False(list.Remove("g"));

        Assert.True(list.Remove(main.Id));
        Assert.Null(list.Selected);
        Assert.Equal([alt.Id], list.Here.Select(a => a.Id));
    }

    [Fact]
    public void RemembersALoginByEmailOnceAndPicksIt()
    {
        var root = new MemorySettings();
        var list = new AccountList(root, new RegionSettings(root, "tw"), "tw");
        Assert.False(list.Remember(" "));
        Assert.Empty(list.Here);

        Assert.True(list.Remember(" a@example.com "));
        var first = list.Selected!;
        Assert.Equal(new Account(first.Id, "tw", "", "a@example.com", false), first);

        list.Edit(first.Id, "主帳號", "a@example.com");
        list.SetSavedPassword(first.Id, true);
        Assert.True(list.Remember("b@example.com"));
        Assert.Equal("b@example.com", list.Selected!.Email);
        Assert.True(list.Remember("A@Example.com"));
        Assert.Equal(2, list.Here.Count);
        Assert.Equal(new Account(first.Id, "tw", "主帳號", "a@example.com", true), list.Selected);
    }

    [Fact]
    public void KeepsWhetherAOneTimePasswordKeyIsSaved()
    {
        var root = new MemorySettings();
        var list = new AccountList(root, new RegionSettings(root, "tw"), "tw");
        var main = list.Add("", "a@example.com")!;
        Assert.False(main.SavedTotp);
        Assert.True(list.SetSavedTotp(main.Id, true));
        Assert.True(list.Find(main.Id)!.SavedTotp);
        Assert.False(list.Find(main.Id)!.SavedPassword);
        Assert.Contains("\"savedTotp\":true", root.GetNode("accounts")!.ToJsonString());
    }

    [Fact]
    public void UnlockingIsLauncherWideAndLocksOnlyAccountsThatSavedPasswordAndKey()
    {
        var root = new MemorySettings();
        var list = new AccountList(root, new RegionSettings(root, "tw"), "tw");
        var bare = list.Add("", "a@example.com")!;
        var saved = list.Add("", "b@example.com")!;
        list.SetSavedTotp(saved.Id, true);
        list.SetSavedPassword(saved.Id, true);
        Assert.False(list.UnlockFirst);
        Assert.False(list.Locks(list.Find(saved.Id)!));

        Assert.True(list.SetUnlockFirst(true));
        Assert.True(new AccountList(root, new RegionSettings(root, "global"), "global").UnlockFirst);
        Assert.True(list.Locks(list.Find(saved.Id)!));
        Assert.False(list.Locks(list.Find(bare.Id)!));
        Assert.False(list.Locks(list.Find(bare.Id)! with { SavedPassword = true }));
        Assert.False(list.Locks(list.Find(bare.Id)! with { SavedTotp = true }));
    }

    [Fact]
    public void ReadsCodesAndFailuresFromTheCore()
    {
        Assert.Equal((true, new OneTimeCode("012345", 90000), (string?)null),
            OneTimeCode.Parse("""{"ok":true,"result":{"code":"012345","expiresAt":90000}}"""));
        Assert.Equal((true, (OneTimeCode?)null, (string?)null), OneTimeCode.Parse("""{"ok":true,"result":null}"""));
        Assert.Equal((false, (OneTimeCode?)null, "invalid"),
            OneTimeCode.Parse("""{"ok":false,"error":"x","kind":"invalid"}"""));
        Assert.Equal("012 345", new OneTimeCode("012345", 0).Spaced);
    }

    [Fact]
    public void CodesStopOnceALoginIsSent()
    {
        foreach (var phase in Enum.GetValues<LaunchPhase>())
        {
            var sent = phase is LaunchPhase.LoggingIn or LaunchPhase.GameRunning or LaunchPhase.Conflict;
            Assert.Equal(!sent, OneTimeCode.Wanted(phase));
        }
    }

    [Fact]
    public void AFailedSaveAddsNothing()
    {
        var root = new MemorySettings { FailWrites = true };
        var list = new AccountList(root, new RegionSettings(root, "tw"), "tw");
        Assert.Null(list.Add("", "a@example.com"));
        Assert.Empty(list.Here);
    }
}
