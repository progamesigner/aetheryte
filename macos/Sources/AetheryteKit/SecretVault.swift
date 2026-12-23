import CryptoKit
import Foundation
import LocalAuthentication

/// Encrypts secrets so that only this device's owner can read them back. Encrypting asks nothing.
public protocol SecretVault: Sendable {
    /// A new key, as data only this device can use.
    func makeKey() throws -> Data
    func seal(_ value: String, with key: Data) throws -> String
    func open(_ sealed: String, with key: Data, as owner: Owner) throws -> String
}

/// HPKE to a Secure Enclave key that needs Touch ID or the Mac's password for every decryption.
public struct SystemVault: SecretVault {
    private static let suite = HPKE.Ciphersuite.P256_SHA256_AES_GCM_256
    private static let info = Data("Aetheryte saved secret".utf8)
    /// An uncompressed P-256 point, which starts every sealed secret.
    private static let encapsulatedSize = 65

    struct Malformed: Error {}

    public init() {}

    public func makeKey() throws -> Data {
        var error: Unmanaged<CFError>?
        guard
            let access = SecAccessControlCreateWithFlags(
                nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage, .userPresence], &error)
        else { throw error?.takeRetainedValue() ?? Malformed() as Error }
        return try SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: access).dataRepresentation
    }

    public func seal(_ value: String, with key: Data) throws -> String {
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: key)
        var sender = try HPKE.Sender(recipientKey: key.publicKey, ciphersuite: Self.suite, info: Self.info)
        let box = try sender.seal(Data(value.utf8))
        return (sender.encapsulatedKey + box).base64EncodedString()
    }

    public func open(_ sealed: String, with key: Data, as owner: Owner) throws -> String {
        guard let data = Data(base64Encoded: sealed), data.count > Self.encapsulatedSize else { throw Malformed() }
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(
            dataRepresentation: key, authenticationContext: owner.context)
        var recipient = try HPKE.Recipient(
            privateKey: key, ciphersuite: Self.suite, info: Self.info,
            encapsulatedKey: data.prefix(Self.encapsulatedSize))
        return String(decoding: try recipient.open(data.dropFirst(Self.encapsulatedSize)), as: UTF8.self)
    }
}
