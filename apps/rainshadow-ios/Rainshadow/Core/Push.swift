// Push relay settings built into the app (SPEC §8.9). They come from build settings
// (project.yml: RS_PUSH_RELAY_URL, RS_PUSH_RELAY_KEY_ID, RS_PUSH_RELAY_KEY, RS_APNS_ENV) via
// Info.plist. Empty URL or key: this build has no notifications.
//
// The key is the relay's public key (`rainshadow-push key list`); caps are sealed to it.

import Foundation

struct PushConfig {
    let relayURL: String
    let keyID: Int
    let relayKey: String
    /// `sandbox` (development builds) or `production`.
    let apnsEnv: String

    static let current: PushConfig? = {
        let info = Bundle.main.infoDictionary ?? [:]
        let s = { (k: String) in (info[k] as? String)?.trimmingCharacters(in: .whitespaces) ?? "" }
        let url = s("RSPushRelayURL")
        let key = s("RSPushRelayKey")
        guard !url.isEmpty, !key.isEmpty else { return nil }
        let env = s("RSAPNSEnvironment")
        return PushConfig(relayURL: url, keyID: Int(s("RSPushRelayKeyID")) ?? 0, relayKey: key,
                          apnsEnv: env == "production" ? "production" : "sandbox")
    }()
}

/// `push_settings`: what Settings shows (the core never returns the token or keys).
struct PushStatus: Decodable {
    let enabled: Bool
    let relayUrl: String?
    let tier: String
    let level: String
}
