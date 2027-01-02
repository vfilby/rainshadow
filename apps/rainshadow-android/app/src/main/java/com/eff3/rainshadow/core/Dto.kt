// Display DTOs from rainshadow-dto (crates/rainshadow-dto; Swift twin:
// apps/rainshadow-ios/Rainshadow/Core/DTO.swift). Decoded with snake_case names. Remote
// strings were already stripped of control and bidi characters in Rust.
package com.eff3.rainshadow.core

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.time.Instant

/** A UI window: status, a network, a channel (by group ID, never by name) or a query. */
@Serializable
data class BufferRef(val kind: String, val network: String? = null, val id: String? = null, val peer: String? = null) {
    val key: String
        get() = when (kind) {
            "network" -> "net:$network"
            "channel" -> "chan:$network:$id"
            "query" -> "query:$network:$peer"
            else -> kind
        }
    val isChannel get() = kind == "channel"
    val isQuery get() = kind == "query"
    /** The network's own buffer: notices (joins, invites, devices, errors) and commands. */
    val isNetwork get() = kind == "network"
    /** A channel or a conversation: somewhere messages are written. */
    val isChat get() = isChannel || isQuery

    val json: JsonObject
        get() = args("kind" to kind, "network" to network, "id" to id, "peer" to peer)
            .let { o -> JsonObject(o.filterValues { it !is kotlinx.serialization.json.JsonNull }) }

    companion object {
        fun network(n: String) = BufferRef("network", network = n)
    }
}

@Serializable
data class ReadPosition(val seq: Long = 0, val atMs: Long = 0, val prevSeq: Long = 0, val prevAtMs: Long = 0)

@Serializable
data class BufferDTO(
    val id: BufferRef,
    val title: String,
    val topic: String? = null,
    val unread: Int = 0,
    val closed: Boolean = false,
    val inviteOnly: Boolean = false,
    val group: String? = null,
    /** The section I see a channel under (my layout, else its shared group); null: the
     *  unnamed top section, and for every other buffer. */
    val section: String? = null,
    /** A channel's place in its network's list (SPEC §8.10); 0 for other buffers. */
    val sort: Int = 0,
    val mentions: Int = 0,
    val lastActivityMs: Long = 0,
    val forYou: Int = 0,
    /** `all` | `for_you` | `quiet`. */
    val notify: String = "all",
    val read: ReadPosition = ReadPosition(),
)

@Serializable
data class NetworkDTO(
    val id: String,
    val name: String,
    val serverUrl: String,
    val myMember: String,
    val myNick: String,
    val myFingerprint: String,
    val iAmOp: Boolean = false,
    val memberCount: Int = 0,
    /** The network's place in my order. */
    val sort: Int = 0,
)

@Serializable
data class ChannelDTO(
    val name: String,
    val display: String,
    val buffer: BufferRef? = null,
    val topic: String = "",
    val closed: Boolean = false,
    val joined: Boolean = false,
    val memberCount: Int? = null,
    val iCreated: Boolean = false,
    val inviteOnly: Boolean = false,
    val group: String? = null,
    val canManage: Boolean = false,
) {
    val key get() = buffer?.key ?: "listed:$name"
}

/** `never` | `yes` | `key_changed`, with when. */
@Serializable
data class Compared(val state: String = "never", val atMs: Long? = null)

@Serializable
data class MemberDTO(
    val id: String,
    val nick: String,
    val op: Boolean = false,
    val fingerprint: String = "",
    val isMe: Boolean = false,
    val compared: Compared = Compared(),
    /** They said they are a bot (SPEC §8.13), with this description; null for people. */
    val bot: String? = null,
    /** Their picture's ID (SPEC §8.14) for `avatar_image`, null for the default orca. Changes with the picture. */
    val avatar: String? = null,
)

@Serializable
data class ReactionDTO(val emoji: String, val nicks: List<String>)

@Serializable
data class FileDTO(val name: String, val mime: String, val size: Long, val cached: Boolean = false, val previewable: Boolean = false)

@Serializable
data class MemberChangeDTO(val kind: String, val nick: String = "", val me: Boolean = false)

@Serializable
data class ForYouReason(val kind: String, val word: String? = null, val root: String? = null) {
    val label: String
        get() = when (kind) {
            "mention" -> "mentions you"
            "highlight" -> "highlight: $word"
            "reply_to_me" -> "replied to you"
            "followed_thread" -> "thread you follow"
            else -> "direct message"
        }
}

@Serializable
data class ChatLine(
    val id: String? = null,
    val buffer: BufferRef,
    val from: String? = null,
    val nick: String = "",
    val tsMs: Long = 0,
    /** `privmsg` | `action` | `notice`. */
    val kind: String = "privmsg",
    val text: String = "",
    val replyTo: String? = null,
    val replyCount: Int = 0,
    val edited: Boolean = false,
    val reactions: List<ReactionDTO> = emptyList(),
    val mine: Boolean = false,
    val mentionsMe: Boolean = false,
    val seq: Long = 0,
    /** `sent` | `pending` | `failed`. */
    val state: String = "sent",
    val failure: String? = null,
    val file: FileDTO? = null,
    val change: MemberChangeDTO? = null,
    val forYou: ForYouReason? = null,
) {
    /** Stable within a buffer: msgid when there is one, else the local sequence number. */
    val key get() = id ?: "seq:$seq"
    val instant: Instant get() = Instant.ofEpochMilli(tsMs)
}

@Serializable
data class ForYouItem(val line: ChatLine, val reason: ForYouReason)

@Serializable
data class CatchUpDTO(val forYou: List<ForYouItem> = emptyList())

@Serializable
data class ThreadSummary(val buffer: BufferRef, val root: String, val following: Boolean = false)

@Serializable
data class MessagePathDTO(
    val id: String,
    val buffer: BufferRef,
    val mine: Boolean = false,
    val state: String = "sent",
    val failure: String? = null,
    val writtenMs: Long = 0,
    val sentMs: Long? = null,
    val serverUrl: String = "",
    val ttlSecs: Long = 0,
    val heldUntilMs: Long = 0,
    val sealedFor: SealedForDTO = SealedForDTO(),
)

/** Who a message was sealed for: recorded on this device, a guess said to be one, or unknown.
 *  Never today's members: someone added since can't open it. */
@Serializable
data class SealedForDTO(
    /** recorded | estimated | unknown | not_sealed */
    val how: String = "unknown",
    /** Everyone but me, sorted. */
    val names: List<String> = emptyList(),
    val changes: Int = 0,
) {
    /** The names (null when not known) and how sure they are, in words. */
    val who: Pair<String?, String>
        get() {
            val all = names + "you"
            val list = if (all.size <= 1) all.joinToString("") else all.dropLast(1).joinToString(", ") + " and " + all.last()
            return when (how) {
                "recorded" -> list to "Recorded on this device at the time."
                "estimated" -> {
                    val since = when (changes) {
                        0 -> "today's members, as this history shows nobody joining or leaving since"
                        1 -> "today's members with the one join or leave since undone"
                        else -> "today's members with the $changes joins and leaves since undone"
                    }
                    "Probably $list." to "Not recorded on this device: that's $since, so it's wrong if this history is missing any."
                }
                "not_sealed" -> null to "Not sealed yet."
                else -> null to "Not recorded on this device, and its history can't account for every join and leave since, so it can't say."
            }
        }
}

@Serializable
data class HistoryPage(val lines: List<ChatLine>, val before: Long? = null)

@Serializable
data class PendingJoinDTO(
    val id: String,
    val serverUrl: String,
    val inviterFingerprint: String,
    val nick: String,
    val sinceMs: Long = 0,
    /** Adding this device with a device link (SPEC §3.2): the code to type on the other device. */
    val linkCode: String? = null,
)

/** A device waiting on one of my device links for its code (SPEC §3.2). */
@Serializable
data class DeviceLinkRequestDTO(val network: String, val name: String, val fingerprint: String, val sinceMs: Long = 0)

@Serializable
data class DeviceDTO(val name: String, val fingerprint: String, val thisDevice: Boolean = false)

/** Account recovery (SPEC §3.3): `recovery_status`. */
@Serializable
data class RecoveryStatusDTO(
    val setUp: Boolean,
    val setUpMs: Long? = null,
    val gating: Boolean,
    val keyCached: Boolean = false,
    val networks: List<NetworkRecoveryDTO> = emptyList(),
    /** Not set up and not declined: offer it, with "Don't ask again" (SPEC §3.3). */
    val suggested: Boolean = false,
)

@Serializable
data class NetworkRecoveryDTO(
    val network: String,
    val name: String,
    val bound: Boolean,
    val gating: Boolean,
    val waitingOn: List<String> = emptyList(),
)

/**
 * History one of my other devices gets from this one (SPEC §8.10), per network and device:
 * `history_transfers`, kept current by the `history_transfer` event. While one is [open], the
 * other device is waiting on this one.
 */
@Serializable
data class HistoryTransferDTO(
    val network: String,
    val device: String,
    val fingerprint: String,
    /** expected | pending | uploading | done | failed */
    val state: String,
    val error: String? = null,
    val atMs: Long = 0,
) {
    val id: String get() = "$network|$fingerprint"
    val open: Boolean get() = state == "expected" || state == "pending" || state == "uploading"
}

@Serializable
data class InviteDTO(val id: String, val createdMs: Long = 0, val used: Boolean = false, val note: String? = null)

@Serializable
data class ConnectivityDTO(val url: String, val online: Boolean, val sinceMs: Long = 0, val queued: Int = 0)

/** A server in use. `version` is its release from `/v2/info` (absent until read, or when the
 *  server predates reporting it); older than the newest release means it needs updating. */
@Serializable
data class ServerDTO(val url: String, val ttlSecs: Long = 0, val version: String? = null)

@Serializable
data class DevMailbox(val inner: String = "", val stored: String = "", val cursor: Long = 0)

@Serializable
data class DevGroup(val buffer: BufferRef, val title: String, val kind: String, val groupId: String, val epoch: Long, val members: Int)

@Serializable
data class DevNetworkDTO(
    val networkId: String,
    val name: String,
    val serverUrl: String,
    val serverNetwork: String,
    val generation: Long,
    val epoch: Long,
    val writeKeyId: String,
    val keyRegistered: Boolean,
    val networkMailbox: DevMailbox,
    val groups: List<DevGroup> = emptyList(),
)

/** From the bridge (crates/rainshadow-ffi/src/state.rs `AppInfo`). */
@Serializable
data class AppInfo(
    val version: String,
    /** `setup` | `locked` | `running` | `error`. */
    val phase: String,
    val startupError: String? = null,
    /** The data dir has a passcode. False: the user declined one; `open_plain` opens it. */
    val encrypted: Boolean = true,
    val biometricUnlock: Boolean = false,
    val biometricAvailable: Boolean = false,
    val biometricUnavailableReason: String? = null,
    val minPasscodeLen: Int = 8,
)

/** `check_update` (crates/rainshadow-ffi/src/dispatch.rs). */
@Serializable
data class UpdateCheck(val current: String, val latest: String? = null, val url: String? = null, val newer: Boolean = false)

/**
 * The JSON part of `enable_biometric_key`'s answer. The wrapping key itself comes first in
 * the same byte array, raw, never through JSON (a `String` copy would live until GC).
 */
@Serializable
data class BiometricAccount(val account: String)

/** `push_settings`: what Settings shows (never the endpoint or keys). */
@Serializable
data class PushSettingsDTO(val enabled: Boolean, val relayUrl: String? = null, val transport: String? = null, val tier: String = "activity", val level: String = "direct")

/**
 * What a bot says it is doing right now (`ActivityDto`, SPEC §8.13), shown dimmed above the
 * composer. [text] null: cleared; "": a plain "thinking…". [thread]: the thread root (64 hex)
 * it is working in. Never stored; the core sends a clear when it lapses.
 */
@Serializable
data class ActivityDTO(
    val buffer: BufferRef,
    val member: String,
    val nick: String,
    val text: String? = null,
    val thread: String? = null,
    val expiresMs: Long = 0,
) {
    val cleared get() = text == null

    /** "orcabot is thinking…" / "orcabot: searching email…". */
    val label: String
        get() {
            val t = text.orEmpty().trim().trimEnd('…', '.').trimEnd()
            return if (t.isEmpty()) "$nick is thinking…" else "$nick: $t…"
        }
}

/** Core events (`EventDto`, tagged by `type`). Unknown types are [Other]. */
sealed interface CoreEvent {
    data class Line(val line: ChatLine) : CoreEvent
    data class LineUpdated(val line: ChatLine) : CoreEvent
    data class LineRemoved(val buffer: BufferRef, val id: String) : CoreEvent
    data class BufferChanged(val buffer: BufferDTO) : CoreEvent
    data class BufferClosed(val buffer: BufferRef) : CoreEvent
    data class BufferRenamed(val from: BufferRef, val to: BufferDTO) : CoreEvent
    data class Topic(val buffer: BufferRef, val topic: String) : CoreEvent
    data class MembersChanged(val buffer: BufferRef) : CoreEvent
    data class NetworkChanged(val network: NetworkDTO, val joined: Boolean) : CoreEvent
    data class NetworkLeft(val network: String) : CoreEvent
    data class DirectoryChanged(val network: String) : CoreEvent
    data class Status(val buffer: BufferRef, val text: String) : CoreEvent
    data class Error(val buffer: BufferRef?, val text: String) : CoreEvent
    data class Connectivity(val serverUrl: String, val online: Boolean, val queued: Int) : CoreEvent
    data class ServerUpdated(val server: ServerDTO) : CoreEvent
    data object ThreadUpdated : CoreEvent
    data class ComparedKeyChanged(val nick: String) : CoreEvent
    data class HistoryTransfer(val transfer: HistoryTransferDTO) : CoreEvent
    data class DeviceLinkRequest(val request: DeviceLinkRequestDTO) : CoreEvent
    data class DeviceLinkCode(val code: String) : CoreEvent
    data object RecoverySuggested : CoreEvent
    /** The notify keys or rosters changed (SPEC §8.9): copy them for the push handler. */
    data object PushKeysChanged : CoreEvent
    /** Someone was admitted on my invite: [nick] is what they asked for, [shownAs] how the roster shows them now (short hex until their nick arrives); fingerprints grouped. */
    data class InviteAdmitted(val network: String, val nick: String, val shownAs: String, val fingerprint: String, val myFingerprint: String) : CoreEvent
    /** A bot's activity line was set, changed or cleared ([ActivityDTO.cleared]). */
    data class Activity(val activity: ActivityDTO) : CoreEvent
    data object Resync : CoreEvent
    data object Other : CoreEvent

    companion object {
        fun parse(bytes: ByteArray): CoreEvent? = runCatching {
            val o = Core.json.parseToJsonElement(bytes.decodeToString()).jsonObject
            fun <T> get(k: String, d: kotlinx.serialization.DeserializationStrategy<T>): T = Core.json.decodeFromJsonElement(d, o.getValue(k))
            fun str(k: String) = o.getValue(k).jsonPrimitive.content
            fun ref(k: String) = get(k, BufferRef.serializer())
            when (o["type"]?.jsonPrimitive?.content) {
                "line" -> Line(get("line", ChatLine.serializer()))
                "line_updated", "seam_updated" -> LineUpdated(get("line", ChatLine.serializer()))
                "line_removed" -> LineRemoved(ref("buffer"), str("id"))
                "buffer_opened", "buffer_updated" -> BufferChanged(get("buffer", BufferDTO.serializer()))
                "buffer_closed" -> BufferClosed(ref("buffer"))
                "buffer_renamed" -> BufferRenamed(ref("from"), get("to", BufferDTO.serializer()))
                "topic" -> Topic(ref("buffer"), str("topic"))
                "members_changed" -> MembersChanged(ref("buffer"))
                "network_joined" -> NetworkChanged(get("network", NetworkDTO.serializer()), joined = true)
                "network_updated" -> NetworkChanged(get("network", NetworkDTO.serializer()), joined = false)
                "network_left" -> NetworkLeft(str("network"))
                "directory_changed" -> DirectoryChanged(str("network"))
                "status" -> Status(ref("buffer"), str("text"))
                "error" -> Error(o["buffer"]?.takeUnless { it is kotlinx.serialization.json.JsonNull }?.let { Core.json.decodeFromJsonElement(BufferRef.serializer(), it) }, str("text"))
                "connectivity" -> Connectivity(str("server_url"), o.getValue("online").jsonPrimitive.booleanOrNull == true,
                    o["queued"]?.jsonPrimitive?.intOrNull ?: 0)
                "server_updated" -> ServerUpdated(get("server", ServerDTO.serializer()))
                "thread_updated" -> ThreadUpdated
                "compared_key_changed" -> ComparedKeyChanged(str("nick"))
                "history_transfer" -> HistoryTransfer(get("transfer", HistoryTransferDTO.serializer()))
                "device_link_request" -> DeviceLinkRequest(get("request", DeviceLinkRequestDTO.serializer()))
                "device_link_code" -> DeviceLinkCode(str("code"))
                "recovery_suggested" -> RecoverySuggested
                "push_keys_changed" -> PushKeysChanged
                "invite_admitted" -> InviteAdmitted(str("network"), str("nick"), str("shown_as"), str("fingerprint"), str("my_fingerprint"))
                "activity" -> Activity(get("activity", ActivityDTO.serializer()))
                "resync", "history_changed" -> Resync
                else -> Other
            }
        }.getOrNull()
    }
}

/** `/command` parsed by the shared Rust parser: `{"kind": "...", "args": ...}`. */
@Serializable
data class ParsedCommand(val kind: String, val args: JsonElement? = null) {
    /** The args when they're a plain string. */
    val string: String? get() = (args as? JsonPrimitive)?.takeIf { it.isString }?.content
    val bool: Boolean? get() = (args as? JsonPrimitive)?.booleanOrNull
    val int: Int? get() = (args as? JsonPrimitive)?.intOrNull
    fun field(k: String): String? = ((args as? JsonObject)?.get(k) as? JsonPrimitive)?.takeIf { it.isString }?.content
    fun flag(k: String): Boolean? = ((args as? JsonObject)?.get(k) as? JsonPrimitive)?.booleanOrNull
}

inline fun <reified T> JsonElement.decode(): T = Core.json.decodeFromJsonElement(this)
