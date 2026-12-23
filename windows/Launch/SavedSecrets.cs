using System.Security.Cryptography;

namespace Aetheryte.Windows;

/// <summary>How asking Windows Hello, or a change that had to ask, ended.</summary>
internal enum HelloResult
{
    Ok,
    Canceled,
    /// <summary>Windows Hello is not set up or not allowed now.</summary>
    Unavailable,
    /// <summary>Busy, locked after too many tries, or an unknown failure.</summary>
    Retry,
    /// <summary>The key is gone, as after Windows Hello was reset: nothing encrypted can be read.</summary>
    Lost,
    /// <summary>The credential store or the settings failed; the kind says which.</summary>
    Failed,
}

/// <summary>Aetheryte's Windows Hello key; tests pass one that never prompts.</summary>
internal interface IHelloKey
{
    /// <summary>
    /// Makes the key, once the user confirms, unless there is one: an installed and a portable
    /// Aetheryte share it, and replacing it would make the other's secrets unreadable.
    /// </summary>
    Task<HelloResult> CreateAsync();

    /// <summary>Signs after the user confirms; the same bytes always give the same signature.</summary>
    Task<(HelloResult Result, byte[]? Signature)> SignAsync(byte[] challenge);
}

/// <summary>The core's credential store: get, set or delete one of an account's secrets.</summary>
internal delegate Task<(bool Ok, string? Value, string? Kind)> SecretCall(string op, string id, string secret, string? value);

/// <summary>What a change or read ended in, and the credential store's failure kind.</summary>
internal readonly record struct SecretResult(HelloResult Result, string? Kind = null)
{
    public static readonly SecretResult Ok = new(HelloResult.Ok);
    public bool IsOk => Result == HelloResult.Ok;
}

/// <summary>
/// Saved passwords and one-time password keys. An account that unlocks with Windows Hello has both
/// encrypted, and its readable ones deleted; every other account keeps them as the store does.
/// </summary>
internal sealed class SavedSecrets(AccountList list, ISettingsStore root, SecretCall store, IHelloKey hello)
{
    private const string KeyKey = "unlockKey";
    private static readonly string[] Kinds = ["password", "totp"];
    /// <summary>Changes run one after another, so none sees another half done.</summary>
    private readonly SemaphoreSlim _gate = new(1, 1);

    private VaultKey? Key => VaultKey.FromJson(root.GetNode(KeyKey));

    /// <summary>Only then is <see cref="Key"/> trusted; an unused one may be from before a reset.</summary>
    private bool AnySealed => list.Here.Any(a => a.Sealed);

    private async Task<T> InOrder<T>(Func<Task<T>> change)
    {
        await _gate.WaitAsync();
        try
        {
            return await change();
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>
    /// A locked account's password and one-time password key, once Windows Hello confirms. Ones
    /// saved before 0.4.6 are encrypted on the way.
    /// </summary>
    public Task<(SecretResult Result, string? Password, string? TotpKey)> UnlockAsync(string id) => InOrder(async () =>
    {
        if (list.Find(id) is not { } account) return (new SecretResult(HelloResult.Canceled), (string?)null, (string?)null);
        var (confirmed, signature) = await ConfirmAsync();
        if (confirmed != HelloResult.Ok) return (new SecretResult(confirmed), null, null);
        var (read, values) = await ReadAsync(account, signature);
        if (!read.IsOk) return (read, null, null);
        // Unlocked either way; a failure to encrypt is tried again at the next unlock.
        if (!account.Sealed) await SealAsync(account, values);
        return (SecretResult.Ok, values[0], values[1]);
    });

    /// <summary>The settings switch. Off asks Windows Hello when it has to decrypt; on, when it needs a key.</summary>
    public Task<SecretResult> SetUnlockFirstAsync(bool on) => InOrder(async () =>
    {
        if (on == list.UnlockFirst) return SecretResult.Ok;
        if (!on)
        {
            var opened = await UnsealAsync([.. list.Here.Where(a => a.Sealed)]);
            if (!opened.IsOk) return opened;
            if (!list.SetUnlockFirst(false)) return new SecretResult(HelloResult.Failed, "save");
            root.SetNode(KeyKey, null);
            return SecretResult.Ok;
        }
        var both = list.Here.Where(a => a is { SavedPassword: true, SavedTotp: true, Sealed: false }).ToList();
        if (both.Count > 0 && !AnySealed)
        {
            var (made, _) = await CreateKeyAsync();
            if (made != HelloResult.Ok) return new SecretResult(made);
        }
        if (!list.SetUnlockFirst(true)) return new SecretResult(HelloResult.Failed, "save");
        foreach (var account in both)
        {
            var (read, values) = await ReadAsync(account, null);
            var done = read.IsOk ? await SealAsync(account, values) : read;
            if (!done.IsOk) return done;
        }
        return SecretResult.Ok;
    });

    /// <summary>
    /// Saves a secret, or forgets it for null. Forgetting one of an encrypted pair decrypts the
    /// other, since one alone fills in without asking.
    /// </summary>
    public Task<SecretResult> StoreAsync(string id, string secret, string? value) => InOrder(async () =>
    {
        if (list.Find(id) is not { } account) return SecretResult.Ok;
        if (value is null && account.Sealed)
        {
            var opened = await UnsealAsync([account]);
            if (!opened.IsOk) return opened;
        }
        if (value is not null && account.Sealed)
        {
            if (Key is not { } key) return new SecretResult(HelloResult.Lost);
            return await CallAsync("set", id, Sealed(secret), SecretVault.Seal(key, value));
        }
        var stored = await CallAsync(value is null ? "delete" : "set", id, secret, value);
        if (!stored.IsOk) return stored;
        var marked = secret == "totp" ? list.SetSavedTotp(id, value is not null) : list.SetSavedPassword(id, value is not null);
        if (!marked) return new SecretResult(HelloResult.Failed, "save");
        if (list.Find(id) is not { Sealed: false } now || !list.Locks(now)) return SecretResult.Ok;
        // Saved already; without a key now, the next unlock encrypts it.
        if (!AnySealed && (await CreateKeyAsync()).Result != HelloResult.Ok) return SecretResult.Ok;
        var (read, values) = await ReadAsync(now, null);
        return read.IsOk ? await SealAsync(now, values) : read;
    });

    /// <summary>Turns unlocking off when the encrypted secrets cannot be read, and forgets those.</summary>
    public Task<SecretResult> ForgetSealedAsync() => InOrder(async () =>
    {
        var result = SecretResult.Ok;
        foreach (var account in list.Here.Where(a => a.Sealed))
        {
            if (!list.SetSavedPassword(account.Id, false) || !list.SetSavedTotp(account.Id, false)
                || !list.SetSealed(account.Id, false)) return new SecretResult(HelloResult.Failed, "save");
            foreach (var kind in Kinds) result = Worse(result, await CallAsync("delete", account.Id, Sealed(kind), null));
        }
        root.SetNode(KeyKey, null);
        return list.SetUnlockFirst(false) ? result : new SecretResult(HelloResult.Failed, "save");
    });

    /// <summary>Deletes what an account that was just removed had saved.</summary>
    public Task<SecretResult> DeleteAsync(Account account) => InOrder(async () =>
    {
        var result = SecretResult.Ok;
        foreach (var (saved, kind) in new[] { (account.SavedPassword, "password"), (account.SavedTotp, "totp") })
        {
            if (saved) result = Worse(result, await CallAsync("delete", account.Id, account.Sealed ? Sealed(kind) : kind, null));
        }
        return result;
    });

    private static string Sealed(string kind) => $"sealed_{kind}";

    private static SecretResult Worse(SecretResult a, SecretResult b) => a.IsOk ? b : a;

    private async Task<SecretResult> CallAsync(string op, string id, string secret, string? value)
    {
        var (ok, _, kind) = await store(op, id, secret, value);
        return ok ? SecretResult.Ok : new SecretResult(HelloResult.Failed, kind);
    }

    /// <summary>Has Windows Hello confirm the user, with a new key when nothing depends on an old one.</summary>
    private async Task<(HelloResult, byte[]? Signature)> ConfirmAsync()
    {
        if (!AnySealed) return await CreateKeyAsync();
        return Key is { } key ? await hello.SignAsync(key.Challenge) : (HelloResult.Lost, null);
    }

    private async Task<(HelloResult Result, byte[]? Signature)> CreateKeyAsync()
    {
        var made = await hello.CreateAsync();
        if (made != HelloResult.Ok) return (made, null);
        var challenge = SecretVault.NewChallenge();
        var signed = await hello.SignAsync(challenge);
        if (signed.Result != HelloResult.Ok || signed.Signature is not { } signature) return signed;
        return root.SetNode(KeyKey, SecretVault.MakeKey(challenge, signature).ToJson())
            ? (HelloResult.Ok, signature)
            : (HelloResult.Retry, null);
    }

    /// <summary>The account's password and one-time password key, decrypted if they are encrypted.</summary>
    private async Task<(SecretResult, string?[] Values)> ReadAsync(Account account, byte[]? signature)
    {
        var values = new string?[Kinds.Length];
        for (var i = 0; i < Kinds.Length; i++)
        {
            var (ok, value, kind) = await store("get", account.Id, account.Sealed ? Sealed(Kinds[i]) : Kinds[i], null);
            if (!ok) return (new SecretResult(HelloResult.Failed, kind), values);
            if (account.Sealed)
            {
                if (value is null || signature is null || Key is not { } key) return (new SecretResult(HelloResult.Lost), values);
                try
                {
                    value = SecretVault.Open(key, signature, value);
                }
                catch (CryptographicException)
                {
                    return (new SecretResult(HelloResult.Lost), values);
                }
            }
            values[i] = value;
        }
        return (SecretResult.Ok, values);
    }

    /// <summary>Replaces an account's readable secrets by encrypted ones, written before the others go.</summary>
    private async Task<SecretResult> SealAsync(Account account, string?[] values)
    {
        if (Key is not { } key || values.Contains(null)) return SecretResult.Ok;
        return await ReplaceAsync(account, k => Sealed(k), v => SecretVault.Seal(key, v), k => k, values, true);
    }

    private async Task<SecretResult> UnsealAsync(IReadOnlyList<Account> accounts)
    {
        if (accounts.Count == 0) return SecretResult.Ok;
        var (confirmed, signature) = await ConfirmAsync();
        if (confirmed != HelloResult.Ok) return new SecretResult(confirmed);
        foreach (var account in accounts)
        {
            var (read, values) = await ReadAsync(account, signature);
            if (!read.IsOk) return read;
            var done = await ReplaceAsync(account, k => k, v => v, k => Sealed(k), values, false);
            if (!done.IsOk) return done;
        }
        return SecretResult.Ok;
    }

    private async Task<SecretResult> ReplaceAsync(
        Account account, Func<string, string> to, Func<string, string> convert, Func<string, string> from, string?[] values, bool sealedNow)
    {
        for (var i = 0; i < Kinds.Length; i++)
        {
            var written = await CallAsync("set", account.Id, to(Kinds[i]), convert(values[i]!));
            if (!written.IsOk) return written;
        }
        if (!list.SetSealed(account.Id, sealedNow)) return new SecretResult(HelloResult.Failed, "save");
        var result = SecretResult.Ok;
        foreach (var kind in Kinds) result = Worse(result, await CallAsync("delete", account.Id, from(kind), null));
        return result;
    }
}
