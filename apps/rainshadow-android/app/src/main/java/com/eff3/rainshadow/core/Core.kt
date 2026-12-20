// The bridge to rainshadow-core (crates/rainshadow-ffi, src/jni.rs). Keys, MLS state and
// passcodes stay in Rust; Kotlin sends JSON arguments and gets display DTOs (JSON) or file
// bytes back. Same methods and arguments as the iOS app and the desktop bridge. Passcodes
// and the biometric wrapping key go as a ByteArray body that is wiped after the call
// (callSecret); the text field's own String is the one copy that can't be wiped.
package com.eff3.rainshadow.core

import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNamingStrategy
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/** The native library. Rust answers every [call] exactly once, on one of its threads. */
object Native {
    init {
        System.loadLibrary("rainshadow_ffi")
    }

    /** Called from a Rust thread. `data` is Kotlin's own copy. */
    fun interface Callback {
        fun onResult(ok: Boolean, data: ByteArray)
    }

    @JvmStatic external fun init(dataDir: String, pollMs: Long, events: Callback): Boolean

    @JvmStatic external fun call(method: String, args: ByteArray?, body: ByteArray?, done: Callback)

    /**
     * Open a notification preview without a core (SPEC §8.9; the push handler runs while
     * the app is locked): the stored `push_notify_keys` bytes, the stored `push_rosters`
     * bytes and the push's `p`. Synchronous. Preview JSON, or a 0 byte followed by an error
     * JSON (`no_key`, `unverified`, `stale`). The caller wipes [keys] afterwards.
     */
    @JvmStatic external fun openPreview(keys: ByteArray, rosters: ByteArray, preview: ByteArray): ByteArray?
}

/**
 * An error from the core: a stable [kind] (`wrong_passcode`, `offline`, `not_permitted`, …)
 * and a message already phrased for display.
 */
@Serializable
class CoreError(val kind: String, override val message: String) : Exception(message)

/** JSON arguments: `args("network" to id, "closed" to false)`. Nulls are sent as null. */
fun args(vararg pairs: Pair<String, Any?>): JsonObject = buildJsonObject {
    for ((k, v) in pairs) put(k, v.toJson())
}

fun Any?.toJson(): JsonElement = when (this) {
    null -> JsonNull
    is JsonElement -> this
    is String -> JsonPrimitive(this)
    is Boolean -> JsonPrimitive(this)
    is Number -> JsonPrimitive(this)
    is BufferRef -> json
    is List<*> -> kotlinx.serialization.json.JsonArray(map { it.toJson() })
    is Map<*, *> -> JsonObject(entries.associate { (k, v) -> k.toString() to v.toJson() })
    else -> error("can't send ${this::class.simpleName} as JSON")
}

object Core {
    @OptIn(ExperimentalSerializationApi::class)
    val json = Json {
        ignoreUnknownKeys = true
        namingStrategy = JsonNamingStrategy.SnakeCase
        explicitNulls = false
        coerceInputValues = true
    }

    private var started = false

    /** Start the bridge on [dataDir]. Events arrive as raw `EventDto` JSON on a Rust thread. */
    @Synchronized
    fun start(dataDir: String, pollMs: Long, onEvent: (ByteArray) -> Unit) {
        check(!started) { "Core.start called twice" }
        check(Native.init(dataDir, pollMs) { _, data -> onEvent(data) }) { "Native.init failed" }
        started = true
    }

    /** Raw call: JSON (or bytes) on success, [CoreError] on failure. */
    suspend fun raw(method: String, a: JsonObject = JsonObject(emptyMap()), body: ByteArray? = null): ByteArray {
        if (!started) throw CoreError("startup", "rainshadow isn't running")
        val argBytes = a.toString().toByteArray()
        return try {
            suspendCancellableCoroutine { cont ->
                Native.call(method, argBytes, body) { ok, data ->
                    if (ok) {
                        cont.resume(data)
                    } else {
                        val e = runCatching { json.decodeFromString<CoreError>(data.decodeToString()) }
                            .getOrElse { CoreError("internal", "rainshadow failed") }
                        cont.resumeWithException(e)
                    }
                }
            }
        } finally {
            argBytes.fill(0)
        }
    }

    suspend inline fun <reified T> call(method: String, a: JsonObject = JsonObject(emptyMap()), body: ByteArray? = null): T =
        json.decodeFromString(raw(method, a, body).decodeToString())

    /**
     * A call that carries a secret (a passcode as UTF-8, or the biometric wrapping key): it
     * goes as the body, never inside the JSON arguments (a String, which can't be wiped),
     * and [secret] is wiped here once the call is over. Rust wipes its own copy.
     */
    suspend inline fun <reified T> callSecret(method: String, secret: ByteArray): T =
        try {
            call(method, body = secret)
        } finally {
            secret.fill(0)
        }

    /** A passcode as the body of [callSecret]. */
    fun passcodeBytes(passcode: String): ByteArray = passcode.toByteArray(Charsets.UTF_8)

    /** For calls whose result doesn't matter (`null`). */
    suspend fun run(method: String, a: JsonObject = JsonObject(emptyMap())) {
        raw(method, a)
    }
}
