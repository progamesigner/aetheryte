using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;

namespace Aetheryte.Windows;

/// <summary>
/// A key pair whose public half encrypts secrets unasked. The private half is itself encrypted with
/// what Windows Hello signs for <see cref="Challenge"/>, the same bytes every time.
/// </summary>
internal sealed record VaultKey(byte[] Challenge, byte[] PublicKey, byte[] WrappedKey)
{
    public JsonObject ToJson() => new()
    {
        ["challenge"] = Convert.ToBase64String(Challenge),
        ["publicKey"] = Convert.ToBase64String(PublicKey),
        ["wrappedKey"] = Convert.ToBase64String(WrappedKey),
    };

    public static VaultKey? FromJson(JsonNode? node)
    {
        try
        {
            return node is JsonObject o
                ? new VaultKey(Bytes(o, "challenge"), Bytes(o, "publicKey"), Bytes(o, "wrappedKey"))
                : null;
        }
        catch (Exception e) when (e is FormatException or InvalidOperationException or ArgumentNullException)
        {
            return null;
        }
    }

    private static byte[] Bytes(JsonObject o, string key) => Convert.FromBase64String(o[key]?.GetValue<string>()!);
}

/// <summary>P-256 key agreement, HKDF-SHA256 and AES-256-GCM. Every failure is a <see cref="CryptographicException"/>.</summary>
internal static class SecretVault
{
    private const int TagSize = 16;
    private static readonly byte[] WrapInfo = "Aetheryte wrapped key"u8.ToArray();
    private static readonly byte[] SealInfo = "Aetheryte saved secret"u8.ToArray();

    public static byte[] NewChallenge() => RandomNumberGenerator.GetBytes(32);

    public static VaultKey MakeKey(byte[] challenge, byte[] signature)
    {
        using var pair = ECDiffieHellman.Create(ECCurve.NamedCurves.nistP256);
        return new VaultKey(
            challenge, pair.ExportSubjectPublicKeyInfo(), Encrypt(signature, WrapInfo, pair.ExportPkcs8PrivateKey()));
    }

    public static string Seal(VaultKey key, string value)
    {
        using var pair = ECDiffieHellman.Create(ECCurve.NamedCurves.nistP256);
        using var recipient = ECDiffieHellman.Create();
        recipient.ImportSubjectPublicKeyInfo(key.PublicKey, out _);
        var sender = pair.ExportSubjectPublicKeyInfo();
        var box = Encrypt(pair.DeriveRawSecretAgreement(recipient.PublicKey), [.. SealInfo, .. sender], Encoding.UTF8.GetBytes(value));
        return Convert.ToBase64String([(byte)sender.Length, .. sender, .. box]);
    }

    public static string Open(VaultKey key, byte[] signature, string sealedValue)
    {
        var data = new byte[sealedValue.Length];
        if (!Convert.TryFromBase64String(sealedValue, data, out var size) || size < 1 || size < 1 + data[0] + TagSize)
            throw new CryptographicException("not a sealed secret");
        var sender = data[1..(1 + data[0])];
        using var pair = ECDiffieHellman.Create();
        pair.ImportPkcs8PrivateKey(Decrypt(signature, WrapInfo, key.WrappedKey), out _);
        using var other = ECDiffieHellman.Create();
        try
        {
            other.ImportSubjectPublicKeyInfo(sender, out _);
        }
        catch (PlatformNotSupportedException e)
        {
            // What a damaged curve name ends in.
            throw new CryptographicException("not a sealed secret", e);
        }
        var shared = pair.DeriveRawSecretAgreement(other.PublicKey);
        return Encoding.UTF8.GetString(Decrypt(shared, [.. SealInfo, .. sender], data[(1 + sender.Length)..size]));
    }

    // Each input key encrypts exactly one message, so a fixed nonce never repeats under a key.
    private static readonly byte[] Nonce = new byte[12];

    private static byte[] Encrypt(byte[] secret, byte[] info, byte[] plain)
    {
        using var aes = new AesGcm(HKDF.DeriveKey(HashAlgorithmName.SHA256, secret, 32, info: info), TagSize);
        var box = new byte[TagSize + plain.Length];
        aes.Encrypt(Nonce, plain, box.AsSpan(TagSize), box.AsSpan(0, TagSize));
        return box;
    }

    private static byte[] Decrypt(byte[] secret, byte[] info, byte[] box)
    {
        if (box.Length < TagSize) throw new CryptographicException("too short");
        using var aes = new AesGcm(HKDF.DeriveKey(HashAlgorithmName.SHA256, secret, 32, info: info), TagSize);
        var plain = new byte[box.Length - TagSize];
        aes.Decrypt(Nonce, box.AsSpan(TagSize), box.AsSpan(0, TagSize), plain);
        return plain;
    }
}
