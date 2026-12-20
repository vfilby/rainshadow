// What the push handler needs while the app is locked (SPEC §8.9), the Android twin of the
// iOS app's shared keychain group (NotifyKeys.swift):
//
//   * the notify keys: the core's `push_notify_keys` answer byte for byte (a JSON array of
//     each notify key's seed and the wake cap it was published with, base64url). They open
//     notification previews and nothing else (not messages, not the data dir).
//   * the rosters (`push_rosters`, not secret): per cap, the devices that may sign its
//     previews and the names to show (#16).
//   * the UnifiedPush registration: the endpoint and the Web Push keys the distributor gave
//     us, so an endpoint that arrives while the app is locked is handed to the core at the
//     next unlock.
//   * how many content-free wake-ups arrived since the app was last unlocked, so the one
//     collapsing notification can say "7 new messages".
//
// Files live under noBackupFilesDir (never backed up or transferred) and are sealed with
// an AndroidKeyStore AES-GCM key that needs no user authentication: the handler runs in
// the background, often with the screen locked, like the iOS extension ("after first
// unlock, this device only"). The key never leaves the Keystore, so a copy of the files
// opens nowhere else. Kotlin never decodes the seeds: the bytes go to Rust
// (`Native.openPreview`) and are wiped after.
package com.eff3.rainshadow.push

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Log
import com.eff3.rainshadow.core.Platform
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** A UnifiedPush registration as the core takes it (`set_push` → `webPush`). */
@Serializable
data class Registration(val endpoint: String, val p256dh: String, val auth: String)

object NotifyStore {
    private const val STORE = "AndroidKeyStore"
    private const val ALIAS = "rainshadow-notify"
    private const val TAG = "rainshadow"
    private val lock = Any()

    private fun dir() = File(Platform.app.noBackupFilesDir, "notify").apply { mkdirs() }
    private fun keysFile() = File(dir(), "keys.bin")
    private fun rostersFile() = File(dir(), "rosters.bin")
    private fun registrationFile() = File(dir(), "registration.bin")
    private val prefs get() = Platform.app.getSharedPreferences("notify", Context.MODE_PRIVATE)

    // ----- the sealing key -----

    private fun newKey(): SecretKey {
        val b = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).apply { init(b.build()) }.generateKey()
    }

    private fun key(create: Boolean): SecretKey? {
        val ks = KeyStore.getInstance(STORE).apply { load(null) }
        (runCatching { ks.getKey(ALIAS, null) as? SecretKey }.getOrNull())?.let { return it }
        return if (create) runCatching { newKey() }.onFailure { Log.w(TAG, "notify key: $it") }.getOrNull() else null
    }

    private fun seal(plain: ByteArray): ByteArray? {
        val k = key(create = true) ?: return null
        val c = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, k) }
        val ct = c.doFinal(plain)
        // 12-byte IV, then the ciphertext and tag.
        return c.iv + ct
    }

    private fun open(sealed: ByteArray): ByteArray? {
        if (sealed.size < 13) return null
        val k = key(create = false) ?: return null
        return runCatching {
            Cipher.getInstance("AES/GCM/NoPadding")
                .apply { init(Cipher.DECRYPT_MODE, k, GCMParameterSpec(128, sealed, 0, 12)) }
                .doFinal(sealed, 12, sealed.size - 12)
        }.getOrNull()
    }

    private fun write(f: File, bytes: ByteArray?) {
        synchronized(lock) {
            val sealed = bytes?.let { seal(it) }
            if (sealed == null) {
                f.delete()
                return
            }
            val tmp = File(f.parentFile, f.name + ".tmp")
            tmp.writeBytes(sealed)
            tmp.renameTo(f)
        }
    }

    private fun read(f: File): ByteArray? = synchronized(lock) {
        if (!f.exists()) null else open(f.readBytes())
    }

    // ----- notify keys and rosters -----

    /** Replace the stored keys with the core's `push_notify_keys` bytes (`[]`: none). */
    fun saveKeys(keys: ByteArray) {
        write(keysFile(), if (keys.contentEquals("[]".toByteArray())) null else keys)
    }

    fun saveRosters(rosters: ByteArray) {
        write(rostersFile(), if (rosters.contentEquals("[]".toByteArray())) null else rosters)
    }

    /**
     * Run [f] with the keys' bytes, which are wiped right after. `null` when none are
     * stored (notifications off, or no cap published yet).
     */
    fun <T> withKeys(f: (keys: ByteArray, rosters: ByteArray) -> T): T? {
        val keys = read(keysFile()) ?: return null
        val rosters = read(rostersFile()) ?: ByteArray(0)
        try {
            return f(keys, rosters)
        } finally {
            keys.fill(0)
        }
    }

    // ----- the registration -----

    fun saveRegistration(r: Registration?) {
        write(registrationFile(), r?.let { Json.encodeToString(Registration.serializer(), it).toByteArray() })
    }

    fun registration(): Registration? =
        read(registrationFile())?.let { runCatching { Json.decodeFromString(Registration.serializer(), it.decodeToString()) }.getOrNull() }

    // ----- the unseen count -----

    /** Add [n] content-free wake-ups; returns the total since the last unlock. */
    fun addUnseen(n: Int): Int = synchronized(lock) {
        val total = prefs.getInt("unseen", 0) + n.coerceAtLeast(1)
        prefs.edit().putInt("unseen", total).apply()
        total
    }

    fun resetUnseen() = synchronized(lock) { prefs.edit().remove("unseen").apply() }

    /** Everything, and the key: when notifications are turned off or the device is erased. */
    fun clear() {
        synchronized(lock) {
            dir().deleteRecursively()
            prefs.edit().clear().apply()
            runCatching { KeyStore.getInstance(STORE).apply { load(null) }.deleteEntry(ALIAS) }
        }
    }
}
