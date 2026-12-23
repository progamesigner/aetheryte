using System.Security.Cryptography;
using Xunit;

namespace Aetheryte.Windows.Tests;

/// <summary>Signs as Windows Hello does, the same bytes the same way, and counts the prompts.</summary>
internal sealed class FakeHello : IHelloKey
{
    private byte[]? _key;
    public HelloResult Answer { get; set; } = HelloResult.Ok;
    public int Asked { get; private set; }

    /// <summary>As resetting Windows Hello does.</summary>
    public void Reset() => _key = null;

    public Task<HelloResult> CreateAsync()
    {
        Asked++;
        if (Answer == HelloResult.Ok) _key ??= RandomNumberGenerator.GetBytes(32);
        return Task.FromResult(Answer);
    }

    public Task<(HelloResult Result, byte[]? Signature)> SignAsync(byte[] challenge)
    {
        Asked++;
        if (Answer != HelloResult.Ok) return Task.FromResult((Answer, (byte[]?)null));
        return Task.FromResult(_key is null ? (HelloResult.Lost, (byte[]?)null) : (HelloResult.Ok, HMACSHA256.HashData(_key, challenge)));
    }
}

public sealed class SavedSecretsTests
{
    private readonly MemorySettings _root = new();
    private readonly Dictionary<string, string> _store = [];
    private readonly FakeHello _hello = new();
    private readonly AccountList _list;
    private readonly SavedSecrets _secrets;
    private readonly string _id;
    private bool _storeFails;

    public SavedSecretsTests()
    {
        _list = new AccountList(_root, new RegionSettings(_root, "tw"), "tw");
        _id = _list.Add("", "a@example.com")!.Id;
        _secrets = new SavedSecrets(_list, _root, Call, _hello);
    }

    private Task<(bool Ok, string? Value, string? Kind)> Call(string op, string id, string secret, string? value)
    {
        if (_storeFails) return Task.FromResult((false, (string?)null, (string?)"unavailable"));
        var name = $"{id}/{secret}";
        if (op == "set") _store[name] = value!;
        if (op == "delete") _store.Remove(name);
        return Task.FromResult((true, op == "get" ? _store.GetValueOrDefault(name) : null, (string?)null));
    }

    private string? Stored(string secret) => _store.GetValueOrDefault($"{_id}/{secret}");

    private async Task SaveBoth()
    {
        Assert.True((await _secrets.StoreAsync(_id, "password", "hunter2")).IsOk);
        Assert.True((await _secrets.StoreAsync(_id, "totp", "GOOD")).IsOk);
    }

    private void AssertSealed()
    {
        Assert.True(_list.Find(_id)!.Sealed);
        Assert.Equal([$"{_id}/sealed_password", $"{_id}/sealed_totp"], _store.Keys.Order());
        Assert.DoesNotContain(_store.Values, v => v.Contains("hunter2") || v.Contains("GOOD"));
    }

    private void AssertReadable()
    {
        Assert.False(_list.Find(_id)!.Sealed);
        Assert.Equal([$"{_id}/password", $"{_id}/totp"], _store.Keys.Order());
        Assert.Equal(("hunter2", "GOOD"), (Stored("password"), Stored("totp")));
    }

    [Fact]
    public async Task TurningUnlockingOnEncryptsAndOffDecryptsAfterAsking()
    {
        await SaveBoth();
        var other = _list.Add("", "b@example.com")!.Id;
        await _secrets.StoreAsync(other, "password", "plain");
        Assert.Equal(0, _hello.Asked);

        Assert.True((await _secrets.SetUnlockFirstAsync(true)).IsOk);
        Assert.Equal("plain", _store[$"{other}/password"]);
        _store.Remove($"{other}/password");
        AssertSealed();

        _hello.Answer = HelloResult.Canceled;
        Assert.Equal(HelloResult.Canceled, (await _secrets.SetUnlockFirstAsync(false)).Result);
        Assert.True(_list.UnlockFirst);
        AssertSealed();

        _hello.Answer = HelloResult.Ok;
        Assert.True((await _secrets.SetUnlockFirstAsync(false)).IsOk);
        Assert.False(_list.UnlockFirst);
        AssertReadable();
        Assert.Null(_root.GetNode("unlockKey"));
    }

    [Fact]
    public async Task CancellingTheFirstKeyLeavesUnlockingOff()
    {
        await SaveBoth();
        _hello.Answer = HelloResult.Canceled;
        Assert.Equal(HelloResult.Canceled, (await _secrets.SetUnlockFirstAsync(true)).Result);
        Assert.False(_list.UnlockFirst);
        AssertReadable();
    }

    [Fact]
    public async Task SecretsSavedBefore046AreEncryptedAtTheNextUnlock()
    {
        await SaveBoth();
        _list.SetUnlockFirst(true);
        _hello.Answer = HelloResult.Canceled;
        Assert.Equal(HelloResult.Canceled, (await _secrets.UnlockAsync(_id)).Result.Result);
        AssertReadable();

        _hello.Answer = HelloResult.Ok;
        Assert.Equal((SecretResult.Ok, "hunter2", "GOOD"), await _secrets.UnlockAsync(_id));
        AssertSealed();
        var asked = _hello.Asked;
        Assert.Equal((SecretResult.Ok, "hunter2", "GOOD"), await _secrets.UnlockAsync(_id));
        Assert.Equal(asked + 1, _hello.Asked);
    }

    [Fact]
    public async Task ChangingOneSecretAsksNothingAndForgettingOneDecryptsTheOther()
    {
        await SaveBoth();
        await _secrets.SetUnlockFirstAsync(true);
        var asked = _hello.Asked;
        Assert.True((await _secrets.StoreAsync(_id, "password", "new")).IsOk);
        Assert.Equal(asked, _hello.Asked);
        Assert.Equal("new", (await _secrets.UnlockAsync(_id)).Password);

        _hello.Answer = HelloResult.Canceled;
        Assert.Equal(HelloResult.Canceled, (await _secrets.StoreAsync(_id, "totp", null)).Result);
        Assert.True(_list.Find(_id) is { SavedTotp: true, Sealed: true });

        _hello.Answer = HelloResult.Ok;
        Assert.True((await _secrets.StoreAsync(_id, "totp", null)).IsOk);
        Assert.True(_list.Find(_id) is { SavedPassword: true, SavedTotp: false, Sealed: false });
        Assert.Equal([$"{_id}/password"], _store.Keys);
        Assert.Equal("new", Stored("password"));

        // Saving a key again makes it an account that unlocks, so both are encrypted again.
        Assert.True((await _secrets.StoreAsync(_id, "totp", "GOOD")).IsOk);
        AssertSealed();
    }

    [Fact]
    public async Task AKeyNothingUsesIsNotTrustedAfterAReset()
    {
        await SaveBoth();
        await _secrets.SetUnlockFirstAsync(true);
        await _secrets.StoreAsync(_id, "totp", null);
        _hello.Reset();
        Assert.True((await _secrets.StoreAsync(_id, "totp", "GOOD")).IsOk);
        AssertSealed();
        Assert.Equal((SecretResult.Ok, "hunter2", "GOOD"), await _secrets.UnlockAsync(_id));
    }

    [Fact]
    public async Task AnotherCopyOfTheAppSharesTheHelloKeyWithoutBreakingThisOne()
    {
        await SaveBoth();
        await _secrets.SetUnlockFirstAsync(true);
        var root = new MemorySettings();
        var list = new AccountList(root, new RegionSettings(root, "tw"), "tw");
        var id = list.Add("", "a@example.com")!.Id;
        var other = new SavedSecrets(list, root, Call, _hello);
        await other.StoreAsync(id, "password", "theirs");
        await other.StoreAsync(id, "totp", "GOOD2");
        Assert.True((await other.SetUnlockFirstAsync(true)).IsOk);
        Assert.Equal((SecretResult.Ok, "theirs", "GOOD2"), await other.UnlockAsync(id));
        Assert.Equal((SecretResult.Ok, "hunter2", "GOOD"), await _secrets.UnlockAsync(_id));
    }

    [Fact]
    public async Task AfterAResetNothingIsRemovedUntilTheUserSaysSo()
    {
        await SaveBoth();
        await _secrets.SetUnlockFirstAsync(true);
        _hello.Reset();
        Assert.Equal(HelloResult.Lost, (await _secrets.UnlockAsync(_id)).Result.Result);
        Assert.Equal(HelloResult.Lost, (await _secrets.SetUnlockFirstAsync(false)).Result);
        AssertSealed();

        Assert.True((await _secrets.ForgetSealedAsync()).IsOk);
        Assert.False(_list.UnlockFirst);
        Assert.Empty(_store);
        Assert.True(_list.Find(_id) is { SavedPassword: false, SavedTotp: false, Sealed: false });

        await SaveBoth();
        Assert.True((await _secrets.SetUnlockFirstAsync(true)).IsOk);
        AssertSealed();
    }

    [Fact]
    public async Task ANewKeyInPlaceOfTheOldOneCannotOpenItsSecrets()
    {
        await SaveBoth();
        await _secrets.SetUnlockFirstAsync(true);
        _hello.Reset();
        await _hello.CreateAsync();
        Assert.Equal(HelloResult.Lost, (await _secrets.UnlockAsync(_id)).Result.Result);
        AssertSealed();
    }

    [Fact]
    public async Task AFailingStoreLosesNothing()
    {
        await SaveBoth();
        _storeFails = true;
        Assert.Equal(new SecretResult(HelloResult.Failed, "unavailable"), await _secrets.SetUnlockFirstAsync(true));
        _storeFails = false;
        AssertReadable();
    }

    [Fact]
    public async Task RemovingAnAccountDeletesItsEncryptedSecretsWithoutAsking()
    {
        await SaveBoth();
        await _secrets.SetUnlockFirstAsync(true);
        var asked = _hello.Asked;
        var account = _list.Find(_id)!;
        _list.Remove(_id);
        Assert.True((await _secrets.DeleteAsync(account)).IsOk);
        Assert.Empty(_store);
        Assert.Equal(asked, _hello.Asked);
    }

    [Fact]
    public void TheVaultOpensOnlyWithTheSameSignatureAndNoTampering()
    {
        var signature = RandomNumberGenerator.GetBytes(256);
        var made = SecretVault.MakeKey(SecretVault.NewChallenge(), signature);
        var key = VaultKey.FromJson(made.ToJson())!;
        foreach (var text in new[] { "", "hunter2", "密碼🔑", new string('x', 500) })
        {
            var sealedText = SecretVault.Seal(key, text);
            Assert.NotEqual(sealedText, SecretVault.Seal(key, text));
            Assert.Equal(text, SecretVault.Open(key, signature, sealedText));
            // The Credential Manager keeps at most 2560 bytes of UTF-16.
            Assert.True(sealedText.Length * 2 <= 2560);
        }
        var box = SecretVault.Seal(key, "hunter2");
        Assert.ThrowsAny<CryptographicException>(() => SecretVault.Open(key, RandomNumberGenerator.GetBytes(256), box));
        var bytes = Convert.FromBase64String(box);
        foreach (var at in Enumerable.Range(0, bytes.Length))
        {
            var bad = (byte[])bytes.Clone();
            bad[at] ^= 1;
            Assert.ThrowsAny<CryptographicException>(() => SecretVault.Open(key, signature, Convert.ToBase64String(bad)));
        }
        Assert.ThrowsAny<CryptographicException>(() => SecretVault.Open(key, signature, "not base64!"));
        Assert.Null(VaultKey.FromJson(null));
        Assert.Null(VaultKey.FromJson(new System.Text.Json.Nodes.JsonObject { ["challenge"] = "?" }));
    }
}
