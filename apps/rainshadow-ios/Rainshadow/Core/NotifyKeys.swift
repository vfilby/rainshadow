// Notify keys (SPEC §8.9): what opens notification previews, in a keychain group shared
// with the Notification Service Extension. Compiled into both targets. The item is the
// core's `push_notify_keys` answer byte for byte: a JSON array of the seed of each notify
// key and the wake cap it was published with (the preview's associated data), both
// base64url. Swift never decodes it: the app stores the core's bytes, and the extension
// hands the item's bytes to `rs_open_preview` and zeroes them right after.
//
// They open previews and nothing else (not messages, not the data dir). They stay readable
// after the first unlock since boot, because the extension runs while rainshadow is locked;
// they never leave this device (ThisDeviceOnly, not synchronizable).
//
// Next to them, the rosters (#16): the core's `push_rosters` answer, also stored as is. For
// each cap, the devices that may sign its previews and the names to show. Not secret; the
// extension shows a preview only if a roster device signed it.
//
// And a third item, not secret either: how many content-free wake-ups arrived since the app
// was last unlocked. The extension adds to it so the device's one collapsing entry can say
// "7 new messages"; the app clears it on unlock. It lives here because the keychain group
// is the storage the two targets share.

import Foundation
import Security

enum NotifyKeys {
    private static let service = "rainshadow.notify-keys"
    private static let account = "keys"
    private static let rostersAccount = "rosters"
    private static let unseenAccount = "unseen"

    /// `$(AppIdentifierPrefix)com.eff3.rainshadow.shared`, from Info.plist.
    private static var group: String? {
        Bundle.main.object(forInfoDictionaryKey: "RSKeychainGroup") as? String
    }

    private static func query(_ account: String = account) -> [String: Any] {
        var q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: false,
        ]
        if let group, !group.isEmpty { q[kSecAttrAccessGroup as String] = group }
        return q
    }

    /// Replace the stored keys with `keys`, the core's `push_notify_keys` bytes (`[]`: none).
    static func save(_ keys: Data) {
        store(keys, account: account)
    }

    /// Replace the stored rosters with the core's `push_rosters` bytes (`[]`: none).
    static func saveRosters(_ rosters: Data) {
        store(rosters, account: rostersAccount)
    }

    private static func store(_ bytes: Data, account: String) {
        SecItemDelete(query(account) as CFDictionary)
        guard !bytes.elementsEqual("[]".utf8) else { return }
        var add = query(account)
        add[kSecValueData as String] = bytes
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(add as CFDictionary, nil)
        if status != errSecSuccess { NSLog("rainshadow: saving notify %@ failed: %d", account, status) }
    }

    /// The stored rosters' bytes (empty when none are stored: nothing will be shown).
    static func rosters() -> Data {
        read(rostersAccount)
    }

    /// Count `n` more content-free wake-ups; returns the total since the app last cleared it.
    static func addUnseen(_ n: Int) -> Int {
        let total = unseen() + max(n, 1)
        store(withUnsafeBytes(of: UInt32(clamping: total).littleEndian) { Data($0) }, account: unseenAccount)
        return total
    }

    /// The app is open: the next folded push starts counting from one again.
    static func clearUnseen() {
        SecItemDelete(query(unseenAccount) as CFDictionary)
    }

    private static func unseen() -> Int {
        let d = read(unseenAccount)
        guard d.count == 4 else { return 0 }
        return Int(UInt32(littleEndian: d.withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) }))
    }

    private static func read(_ account: String) -> Data {
        var q = query(account)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let data = out as? Data else { return Data() }
        return data
    }

    /// Run `body` on the stored keys' bytes, then zero them. The buffer is the one the
    /// keychain made for this read, so nothing else holds it; Swift makes no copy.
    /// `nil` when nothing is stored.
    static func withKeys<R>(_ body: (UnsafeRawBufferPointer) -> R) -> R? {
        var q = query()
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let out,
              CFGetTypeID(out) == CFDataGetTypeID() else { return nil }
        let data = out as! CFData
        let len = CFDataGetLength(data)
        guard len > 0, let ptr = CFDataGetBytePtr(data) else { return nil }
        defer { _ = memset_s(UnsafeMutableRawPointer(mutating: ptr), len, 0, len) }
        return body(UnsafeRawBufferPointer(start: ptr, count: len))
    }

    static func clear() {
        SecItemDelete(query() as CFDictionary)
        SecItemDelete(query(rostersAccount) as CFDictionary)
        SecItemDelete(query(unseenAccount) as CFDictionary)
    }
}
