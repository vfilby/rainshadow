// Notification Service Extension (SPEC §8.9). Every rainshadow push arrives saying "New
// activity". If it carries a sealed preview (`p`) and one of the notify keys the app left
// in the shared keychain opens it (each under the cap it was published with), the preview
// is less than an hour old by its own timestamp, and a device in that cap's roster signed
// it (#16), the text is replaced with what the sender's tier allowed (network, channel and
// who, named as this device knows them; or the message). Nothing else: no core, no data
// dir, no network. Anything that fails, including a stale preview the relay re-attached or
// one a group member forged, leaves the content-free text.
//
// A push with a preview is one entry per message, threaded by conversation. A push without
// one is the device's single collapsing entry: it carries how many wake-ups it stands for
// (`n`), and the extension keeps a running count since the app was last unlocked, so the
// entry reads "7 new messages" rather than "New activity" again. `paused` marks the push
// that hit a sender's or the device's limit: more is waiting, and nothing more arrives for
// a minute.

import Foundation
import RainshadowFFI
import UserNotifications

final class NotificationService: UNNotificationServiceExtension {
    private var contentHandler: ((UNNotificationContent) -> Void)?
    private var fallback: UNMutableNotificationContent?

    static let pausedLine = "More messages are waiting. Notifications are paused for a minute."

    override func didReceive(_ request: UNNotificationRequest,
                             withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void) {
        self.contentHandler = contentHandler
        let content = (request.content.mutableCopy() as? UNMutableNotificationContent) ?? UNMutableNotificationContent()
        content.title = "rainshadow"
        content.body = "New activity"
        content.threadIdentifier = "rainshadow"
        let info = request.content.userInfo
        let paused = (info["paused"] as? Bool) ?? false
        fallback = content
        if let sealed = info["p"] as? String {
            if let p = Self.open(sealed) {
                Self.apply(p, to: content)
            }
            if paused {
                content.body += "\n" + Self.pausedLine
            }
        } else {
            let total = NotifyKeys.addUnseen((info["n"] as? Int) ?? 1)
            if total > 1 {
                content.body = "\(total) new messages"
            }
            if paused {
                content.body += "\n" + Self.pausedLine
            }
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
        let rosters = [UInt8](NotifyKeys.rosters())
        // Synchronous: the callback runs before rs_open_preview returns.
        _ = NotifyKeys.withKeys { keys in
            rosters.withUnsafeBufferPointer { r in
                preview.withUnsafeBufferPointer { p in
                    rs_open_preview(keys.bindMemory(to: UInt8.self).baseAddress, keys.count, r.baseAddress, r.count,
                                    p.baseAddress, p.count, { ctx, ok, data, len in
                        guard ok, let ctx, let data else { return }
                        Unmanaged<Box>.fromOpaque(ctx).takeUnretainedValue().result = Data(bytes: data, count: len)
                    }, ctx)
                }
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
