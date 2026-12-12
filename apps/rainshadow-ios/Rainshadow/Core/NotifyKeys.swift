// Notify keys (SPEC §8.9): what opens notification previews, in a keychain group shared
// with the Notification Service Extension. Compiled into both targets. Each entry is the
// seed of a notify key and the wake cap it was published with (the preview's associated
// data), both base64url, as the core hands them out.
//
// They open previews and nothing else (not messages, not the data dir). They stay readable
// after the first unlock since boot, because the extension runs while rainshadow is locked;
// they never leave this device (ThisDeviceOnly, not synchronizable).

import Foundation
import Security

struct NotifyKey: Codable {
    let cap: String
    let seed: String
}

enum NotifyKeys {
    private static let service = "rainshadow.notify-keys"
    private static let account = "keys"

    /// `$(AppIdentifierPrefix)com.eff3.rainshadow.shared`, from Info.plist.
    private static var group: String? {
        Bundle.main.object(forInfoDictionaryKey: "RSKeychainGroup") as? String
    }

    private static func query() -> [String: Any] {
        var q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: false,
        ]
        if let group, !group.isEmpty { q[kSecAttrAccessGroup as String] = group }
        return q
    }

    /// Replace the stored keys.
    static func save(_ keys: [NotifyKey]) {
        SecItemDelete(query() as CFDictionary)
        guard !keys.isEmpty, let data = try? JSONEncoder().encode(keys) else { return }
        var add = query()
        add[kSecValueData as String] = data
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(add as CFDictionary, nil)
        if status != errSecSuccess { NSLog("rainshadow: saving notify keys failed: %d", status) }
    }

    static func load() -> [NotifyKey] {
        var q = query()
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let data = out as? Data else { return [] }
        return (try? JSONDecoder().decode([NotifyKey].self, from: data)) ?? []
    }

    static func clear() {
        SecItemDelete(query() as CFDictionary)
    }
}
