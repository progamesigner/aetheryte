using Windows.Security.Credentials;
using Windows.Security.Cryptography;

namespace Aetheryte.Windows;

/// <summary>The key Windows Hello keeps for Aetheryte, under this Windows account and on this device.</summary>
internal sealed class HelloKey : IHelloKey
{
    private const string Name = "Aetheryte";

    public static async Task<bool> IsAvailableAsync() => await KeyCredentialManager.IsSupportedAsync();

    public async Task<HelloResult> CreateAsync()
    {
        if (!await IsAvailableAsync()) return HelloResult.Unavailable;
        if ((await KeyCredentialManager.OpenAsync(Name)).Status == KeyCredentialStatus.Success) return HelloResult.Ok;
        return Result((await KeyCredentialManager.RequestCreateAsync(Name, KeyCredentialCreationOption.FailIfExists)).Status);
    }

    public async Task<(HelloResult Result, byte[]? Signature)> SignAsync(byte[] challenge)
    {
        // Checked first: with Windows Hello off, a key that still exists could read as gone.
        if (!await IsAvailableAsync()) return (HelloResult.Unavailable, null);
        var opened = await KeyCredentialManager.OpenAsync(Name);
        if (opened.Status != KeyCredentialStatus.Success) return (Result(opened.Status), null);
        var signed = await opened.Credential.RequestSignAsync(CryptographicBuffer.CreateFromByteArray(challenge));
        if (signed.Status != KeyCredentialStatus.Success) return (Result(signed.Status), null);
        CryptographicBuffer.CopyToByteArray(signed.Result, out var signature);
        return (HelloResult.Ok, signature);
    }

    private static HelloResult Result(KeyCredentialStatus status) => status switch
    {
        KeyCredentialStatus.Success => HelloResult.Ok,
        KeyCredentialStatus.UserCanceled or KeyCredentialStatus.UserPrefersPassword => HelloResult.Canceled,
        KeyCredentialStatus.NotFound => HelloResult.Lost,
        _ => HelloResult.Retry,
    };
}
