import Foundation
import Security

/// The secret that authenticates manifest approvals in `trust.json`.
///
/// Any process running as the user can write that file, so the Rust layer only accepts records
/// signed with this key. It lives in the user's login Keychain, where other programs need the
/// user's permission to read it. When it cannot be read or created, the app passes no key and
/// nothing is trusted.
enum TrustKey {
    private static let service = "io.github.ohurtadon.portinel.trust-key"
    private static let account = "manifest-approvals"
    private static let length = 32

    /// Returns the stored key, creating it on first use, or empty data when the Keychain refuses.
    static func load() -> Data {
        if let existing = read() { return existing }
        guard let created = random() else { return Data() }
        let attributes: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecValueData as String: created,
        ]
        switch SecItemAdd(attributes as CFDictionary, nil) {
        case errSecSuccess: return created
        // Another instance created it first.
        case errSecDuplicateItem: return read() ?? Data()
        default: return Data()
        }
    }

    private static func read() -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var result: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess,
              let data = result as? Data, data.count == length
        else { return nil }
        return data
    }

    private static func random() -> Data? {
        var bytes = [UInt8](repeating: 0, count: length)
        guard SecRandomCopyBytes(kSecRandomDefault, length, &bytes) == errSecSuccess else { return nil }
        return Data(bytes)
    }
}
