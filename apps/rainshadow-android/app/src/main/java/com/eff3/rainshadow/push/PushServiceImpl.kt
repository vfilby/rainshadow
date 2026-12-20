// Where UnifiedPush messages arrive (SPEC §8.9). The connector (org.unifiedpush.android)
// receives the distributor's broadcasts, decrypts each message with the registration's
// Web Push keys (RFC 8291) and calls this service, in the app's process, whether or not
// the app is open. The app is usually locked here: no core, no data dir. What's needed is
// in NotifyStore, and opening a preview is one call into Rust that needs no core.
package com.eff3.rainshadow.push

import android.os.Handler
import android.os.Looper
import android.util.Log
import com.eff3.rainshadow.core.AppModel
import com.eff3.rainshadow.core.Core
import com.eff3.rainshadow.core.Native
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage

class PushServiceImpl : PushService() {
    private val main = Handler(Looper.getMainLooper())

    /** The distributor gave us (or changed) our push resource. Kept; handed to the core at the next unlock. */
    override fun onNewEndpoint(endpoint: PushEndpoint, instance: String) {
        val keys = endpoint.pubKeySet
        if (keys == null) {
            // A distributor that doesn't do Web Push encryption (pre-3.0): the relay only
            // sends encrypted bodies, so this registration can't be used.
            Log.w(TAG, "distributor gave an endpoint without Web Push keys; ignoring it")
            main.post { AppModel.onPushRegistrationFailed("Your UnifiedPush app is too old for encrypted messages. Update it or pick another.") }
            return
        }
        NotifyStore.saveRegistration(Registration(endpoint.url, keys.pubKey, keys.auth))
        main.post { AppModel.onPushRegistration() }
    }

    override fun onMessage(message: PushMessage, instance: String) {
        if (!message.decrypted) {
            // Only the relay posts to our endpoint, always encrypted. Anything else is noise.
            Log.w(TAG, "push message not decrypted; dropped")
            return
        }
        val o = runCatching { Core.json.parseToJsonElement(message.content.decodeToString()).jsonObject }.getOrNull() ?: return
        val paused = o["paused"]?.jsonPrimitive?.booleanOrNull == true
        val sealed = o["p"]?.jsonPrimitive?.content
        if (sealed == null) {
            Notifier.showActivity(NotifyStore.addUnseen(o["n"]?.jsonPrimitive?.intOrNull ?: 1), paused)
            return
        }
        val preview = open(sealed)
        if (preview != null) Notifier.showPreview(preview, paused)
        else Notifier.showActivity(NotifyStore.addUnseen(1), paused)
    }

    override fun onRegistrationFailed(reason: FailedReason, instance: String) {
        val text = when (reason) {
            FailedReason.VAPID_REQUIRED -> "Your UnifiedPush app wants a VAPID key this build of rainshadow wasn't given."
            FailedReason.NETWORK -> "Your UnifiedPush app couldn't reach its server. It retries by itself."
            FailedReason.ACTION_REQUIRED -> "Your UnifiedPush app needs something from you first. Open it."
            else -> "Your UnifiedPush app couldn't register rainshadow."
        }
        main.post { AppModel.onPushRegistrationFailed(text) }
    }

    override fun onUnregistered(instance: String) {
        NotifyStore.saveRegistration(null)
        main.post { AppModel.onPushUnregistered() }
    }

    /**
     * Open a sealed preview with the stored notify keys and check it against the rosters,
     * in Rust. The keys' bytes are handed over as they are and wiped after; `null` when no
     * key opens it, nobody in the roster signed it, or it is stale: the generic text then.
     */
    private fun open(sealed: String): PreviewOut? = NotifyStore.withKeys { keys, rosters ->
        val out = Native.openPreview(keys, rosters, sealed.toByteArray()) ?: return@withKeys null
        if (out.isEmpty() || out[0] == 0.toByte()) {
            // An ErrorDto follows the 0 byte: `no_key`, `unverified`, `stale`.
            Log.i(TAG, "preview not shown: ${runCatching { out.decodeToString(1, out.size) }.getOrDefault("")}")
            return@withKeys null
        }
        runCatching { Core.json.decodeFromString(PreviewOut.serializer(), out.decodeToString()) }.getOrNull()
    }

    private companion object {
        const val TAG = "rainshadow"
    }
}
