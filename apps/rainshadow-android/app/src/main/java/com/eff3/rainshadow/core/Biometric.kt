// "Unlock with fingerprint or face" (SPEC §9.1), Android's way.
//
// The core makes a random 32-byte wrapping key and keeps the data key wrapped under it in
// vault.json (as on iOS); the passcode always works too. iOS keeps the wrapping key in the
// Keychain behind Face ID. Here it's sealed (AES-GCM) with an Android Keystore key that:
//   * needs a strong (class 3) biometric for every use, and nothing else (no PIN fallback),
//   * is invalidated when a fingerprint or face is enrolled (or all are removed),
//   * needs the device unlocked (Android 9+), and lives in StrongBox when the phone has one,
//   * never leaves the secure hardware.
// The sealed blob is in no_backup/biometric.json, outside the data dir. Rust hands the
// wrapping key to Kotlin once, when this is turned on (`enable_biometric_key`, as raw bytes
// in a ByteArray), and gets it back at unlock (`unlock_biometric`, the raw key as the call's
// body); Kotlin wipes its copies right after. The key never becomes a String.
//
// Any Keystore failure (a corrupt or unreadable entry, a key the hardware no longer accepts)
// ends in `forget()` and a plain message that says to use the passcode: the passcode
// wrapping always stays, so nothing is lost.
package com.eff3.rainshadow.core

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

object Biometric {
    private const val ALIAS = "rainshadow-biometric-unlock"
    private const val STORE = "AndroidKeyStore"

    @Serializable
    private data class Sealed(val account: String, val iv: String, val data: String)

    private fun file() = File(Platform.app.noBackupFilesDir, "biometric.json")

    /** `null` when strong biometric unlock works here; otherwise why not (display-ready). */
    fun unavailableReason(): String? = when (BiometricManager.from(Platform.app).canAuthenticate(BIOMETRIC_STRONG)) {
        BiometricManager.BIOMETRIC_SUCCESS -> null
        BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> "Set up a fingerprint (or face unlock that Android rates as strong) in Android Settings first."
        BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE -> "This device has no fingerprint or face sensor that's secure enough."
        BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE -> "The fingerprint or face sensor isn't available right now."
        BiometricManager.BIOMETRIC_ERROR_SECURITY_UPDATE_REQUIRED -> "Android needs a security update before biometric unlock can be used."
        else -> "Biometric unlock isn't available on this device."
    }

    /** A sealed key is stored (whether it still opens is only known after the prompt). */
    fun hasSealedKey(): Boolean = file().exists()

    fun forget() {
        file().delete()
        runCatching { KeyStore.getInstance(STORE).apply { load(null) }.deleteEntry(ALIAS) }
    }

    private fun newKey(strongBox: Boolean): SecretKey {
        val b = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
        if (Build.VERSION.SDK_INT >= 30) {
            b.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
        } else {
            @Suppress("DEPRECATION") b.setUserAuthenticationValidityDurationSeconds(-1)
        }
        if (Build.VERSION.SDK_INT >= 28) {
            b.setUnlockedDeviceRequired(true)
            if (strongBox) b.setIsStrongBoxBacked(true)
        }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).apply { init(b.build()) }.generateKey()
    }

    private fun freshKey(): SecretKey {
        runCatching { KeyStore.getInstance(STORE).apply { load(null) }.deleteEntry(ALIAS) }
        val strongBox = Build.VERSION.SDK_INT >= 28 &&
            Platform.app.packageManager.hasSystemFeature(android.content.pm.PackageManager.FEATURE_STRONGBOX_KEYSTORE)
        return if (strongBox) runCatching { newKey(true) }.getOrElse { newKey(false) } else newKey(false)
    }

    /** The sealing key, or `null` if it's gone or the Keystore can't produce it (corrupt entry). */
    private fun existingKey(): SecretKey? =
        runCatching { KeyStore.getInstance(STORE).apply { load(null) }.getKey(ALIAS, null) as? SecretKey }.getOrNull()

    private const val NO_LONGER_WORKS = "Biometric unlock no longer works on this device; use the passcode, then turn it on again in Settings."

    private suspend fun authenticate(activity: FragmentActivity, cipher: Cipher, title: String, subtitle: String): Cipher {
        // BiometricPrompt silently ignores a request once the activity has saved its state
        // (in the background): it would never answer, so don't ask.
        if (activity.supportFragmentManager.isStateSaved) throw CoreError("cancelled", "rainshadow isn't in front")
        return suspendCancellableCoroutine { cont ->
            val prompt = BiometricPrompt(activity, ContextCompat.getMainExecutor(activity), object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    val c = result.cryptoObject?.cipher
                    if (c != null) cont.resume(c) else cont.resumeWithException(CoreError("biometric", "The biometric check didn't unlock the key."))
                }

                override fun onAuthenticationError(code: Int, msg: CharSequence) {
                    val kind = if (code == BiometricPrompt.ERROR_USER_CANCELED || code == BiometricPrompt.ERROR_NEGATIVE_BUTTON ||
                        code == BiometricPrompt.ERROR_CANCELED) "cancelled" else "biometric"
                    if (cont.isActive) cont.resumeWithException(CoreError(kind, msg.toString()))
                }
            })
            val info = BiometricPrompt.PromptInfo.Builder()
                .setTitle(title)
                .setSubtitle(subtitle)
                .setNegativeButtonText("Use passcode")
                .setAllowedAuthenticators(BIOMETRIC_STRONG)
                .setConfirmationRequired(false)
                .build()
            prompt.authenticate(info, BiometricPrompt.CryptoObject(cipher))
            cont.invokeOnCancellation { prompt.cancelAuthentication() }
        }
    }

    /**
     * Turn it on: a biometric prompt, then the core makes the wrapping key and this seals it.
     * Anything failing after the core made it turns it off again, so the vault never names
     * a key nobody can produce.
     */
    suspend fun enable(activity: FragmentActivity): AppInfo {
        unavailableReason()?.let { throw CoreError("biometric", it) }
        val cipher = try {
            Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, freshKey()) }
        } catch (e: Exception) {
            forget()
            throw CoreError("biometric", "The Android Keystore couldn't make a key for biometric unlock; the passcode still works.")
        }
        val authed = authenticate(activity, cipher, "Turn on biometric unlock", "Confirm it's you")
        // From here on the core may have written the wrapping into the vault: whatever fails
        // (even this coroutine being cancelled) turns it off again, so the vault never names a
        // key nobody can produce. The core runs the call to completion even if the app locks
        // meanwhile, so the answer always says which of the two happened.
        var out = ByteArray(0)
        try {
            // 32 raw key bytes, then {"account":…}: the key never becomes a String.
            out = Core.raw("enable_biometric_key")
            if (out.size < 32) throw CoreError("biometric", "The core returned no wrapping key.")
            val account = Core.json.decodeFromString(BiometricAccount.serializer(), out.decodeToString(32, out.size)).account
            val sealed = authed.doFinal(out, 0, 32)
            val s = Sealed(account, b64(authed.iv), b64(sealed))
            val f = file()
            val tmp = File(f.parentFile, f.name + ".tmp")
            tmp.writeText(Core.json.encodeToString(Sealed.serializer(), s))
            if (!tmp.renameTo(f)) throw CoreError("io", "couldn't save the biometric key")
        } catch (e: Exception) {
            withContext(NonCancellable) {
                forget()
                runCatching { Core.run("set_biometric", args("enabled" to false)) }
            }
            throw if (e is CoreError || e is CancellationException) e else CoreError("biometric", e.message ?: "couldn't turn on biometric unlock")
        } finally {
            out.fill(0)
        }
        return Core.call("app_info")
    }

    /** Turn it off: the core drops its wrapping, the Keystore key and the blob go. */
    suspend fun disable(): AppInfo {
        val info: AppInfo = Core.call("set_biometric", args("enabled" to false))
        forget()
        return info
    }

    /** The prompt, then unlock the core with the unsealed wrapping key. */
    suspend fun unlock(activity: FragmentActivity): AppInfo {
        val s = runCatching { Core.json.decodeFromString(Sealed.serializer(), file().readText()) }.getOrNull()
            ?: throw CoreError("biometric", "Biometric unlock isn't set up here; use the passcode.")
        val key = existingKey() ?: run {
            forget()
            throw CoreError("biometric", NO_LONGER_WORKS)
        }
        val cipher = try {
            Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, unb64(s.iv))) }
        } catch (e: KeyPermanentlyInvalidatedException) {
            // A fingerprint or face was added (or all removed) since this was set up.
            forget()
            throw CoreError("biometric", "Biometrics changed on this device, so biometric unlock was turned off. Use the passcode, then turn it on again in Settings.")
        } catch (e: Exception) {
            // A corrupt blob, or an entry the Keystore refuses (UnrecoverableKeyException,
            // InvalidKeyException, …): not an error to show raw, and not worth keeping.
            forget()
            throw CoreError("biometric", NO_LONGER_WORKS)
        }
        val authed = authenticate(activity, cipher, "Unlock rainshadow", "")
        // A blob that doesn't authenticate (edited, or sealed by a key that's since changed).
        val raw = try { authed.doFinal(unb64(s.data)) } catch (e: Exception) {
            forget()
            throw CoreError("biometric", NO_LONGER_WORKS)
        }
        // The raw key is the call's body, wiped once the call is over (callSecret).
        return Core.callSecret("unlock_biometric", raw)
    }

    private fun b64(b: ByteArray) = Base64.encodeToString(b, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
    private fun unb64(s: String) = Base64.decode(s, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
}
