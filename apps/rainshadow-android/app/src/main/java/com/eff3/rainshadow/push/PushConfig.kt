// The push relay this build was made with (SPEC §8.9), from BuildConfig (app/build.gradle.kts,
// RS_PUSH_RELAY_* / RS_PUSH_VAPID_KEY). Null when the build has no relay: Settings says
// "Not in this build" and nothing below ever runs.
package com.eff3.rainshadow.push

import com.eff3.rainshadow.BuildConfig

class PushConfig(
    /** `https://push.example`. */
    val relayUrl: String,
    /** The relay key caps are sealed to, and its X-Wing public key (base64url). */
    val relayKeyId: Int,
    val relayPublicKey: String,
    /**
     * The relay's VAPID public key (RFC 8292, base64url of the uncompressed P-256 point):
     * registered with the UnifiedPush distributor, which may insist on it. Empty when the
     * relay was built without Web Push; registration then goes without.
     */
    val vapidKey: String?,
) {
    companion object {
        val current: PushConfig? by lazy {
            val url = BuildConfig.PUSH_RELAY_URL.trim()
            val key = BuildConfig.PUSH_RELAY_KEY.trim()
            if (url.isEmpty() || key.isEmpty()) null
            else PushConfig(url, BuildConfig.PUSH_RELAY_KEY_ID, key, BuildConfig.PUSH_VAPID_KEY.trim().ifEmpty { null })
        }
    }
}
