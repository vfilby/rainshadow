// Notification Service Extension (SPEC §8.9). Every rainshadow push arrives saying "New
// activity". If it carries a sealed preview (`p`) and one of the notify keys the app left
// in the shared keychain opens it (each under the cap it was published with), and the
// preview is less than an hour old by its own timestamp, the text is replaced with what
// the sender's tier allowed (network, channel and who; or the message). Nothing else: no
// core, no data dir, no network. Anything that fails, including a stale preview the relay
// re-attached, leaves the content-free text.

import Foundation
import RainshadowFFI
import UserNotifications

final class NotificationService: UNNotificationServiceExtension {
    private var contentHandler: ((UNNotificationContent) -> Void)?
    private var fallback: UNMutableNotificationContent?

    override func didReceive(_ request: UNNotificationRequest,
                             withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void) {
        self.contentHandler = contentHandler
        let content = (request.content.mutableCopy() as? UNMutableNotificationContent) ?? UNMutableNotificationContent()
        content.title = "rainshadow"
        content.body = "New activity"
        content.threadIdentifier = "rainshadow"
        fallback = content
        if let sealed = request.content.userInfo["p"] as? String, let p = Self.open(sealed) {
            Self.apply(p, to: content)
        }
        contentHandler(content)
    }

    override func serviceExtensionTimeWillExpire() {
        if let contentHandler, let fallback { contentHandler(fallback) }
    }

    struct Preview: Decodable {
        let network: String
        let channel: String?
        let sender: String
        let text: String?
        let invite: Bool
    }

    private final class Box { var result: Data? }

    /// The notify keys are read from the keychain only for this one call, handed to Rust as
    /// the keychain's own bytes (never decoded into Swift strings), and zeroed right after.
    static func open(_ sealed: String) -> Preview? {
        let box = Box()
        let ctx = Unmanaged.passUnretained(box).toOpaque()
        let preview = Array(sealed.utf8)
        // Synchronous: the callback runs before rs_open_preview returns.
        _ = NotifyKeys.withKeys { keys in
            preview.withUnsafeBufferPointer { p in
                rs_open_preview(keys.bindMemory(to: UInt8.self).baseAddress, keys.count, p.baseAddress, p.count, { ctx, ok, data, len in
                    guard ok, let ctx, let data else { return }
                    Unmanaged<Box>.fromOpaque(ctx).takeUnretainedValue().result = Data(bytes: data, count: len)
                }, ctx)
            }
        }
        return box.result.flatMap { try? JSONDecoder().decode(Preview.self, from: $0) }
    }

    static func apply(_ p: Preview, to c: UNMutableNotificationContent) {
        c.threadIdentifier = "rainshadow.\(p.network).\(p.channel ?? p.sender)"
        if p.invite {
            c.title = "Invitation"
            c.subtitle = p.network
            c.body = p.channel.map { "\(p.sender) invited you to \($0)" } ?? "\(p.sender) wants to talk"
            return
        }
        switch p.channel {
        case .some(let channel):
            c.title = channel
            c.subtitle = p.network
            c.body = p.text.map { "\(p.sender): \($0)" } ?? "\(p.sender) wrote"
        case .none:
            c.title = p.sender
            c.subtitle = p.network
            c.body = p.text ?? "Sent you a message"
        }
    }
}
