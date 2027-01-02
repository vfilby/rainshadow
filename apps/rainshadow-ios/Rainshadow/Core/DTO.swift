// Display DTOs from rainshadow-dto (crates/rainshadow-dto; TypeScript twin:
// apps/rainshadow-desktop/src/lib/api/bindings.ts). Decoded with convertFromSnakeCase.
// Remote strings were already stripped of control and bidi characters in Rust.

import Foundation

/// A UI window: status, a network, a channel (by group ID, never by name) or a query.
enum BufferRef: Codable, Hashable, Identifiable {
    case status
    case network(network: String)
    case channel(network: String, id: String)
    case query(network: String, peer: String)

    private enum K: String, CodingKey { case kind, network, id, peer }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: K.self)
        switch try c.decode(String.self, forKey: .kind) {
        case "status": self = .status
        case "network": self = .network(network: try c.decode(String.self, forKey: .network))
        case "channel":
            self = .channel(network: try c.decode(String.self, forKey: .network), id: try c.decode(String.self, forKey: .id))
        case "query":
            self = .query(network: try c.decode(String.self, forKey: .network), peer: try c.decode(String.self, forKey: .peer))
        case let k: throw DecodingError.dataCorruptedError(forKey: .kind, in: c, debugDescription: "buffer kind \(k)")
        }
    }

    func encode(to encoder: Encoder) throws { try json.encode(to: encoder) }

    var json: J {
        switch self {
        case .status: return .o(["kind": .s("status")])
        case .network(let n): return .o(["kind": .s("network"), "network": .s(n)])
        case .channel(let n, let id): return .o(["kind": .s("channel"), "network": .s(n), "id": .s(id)])
        case .query(let n, let p): return .o(["kind": .s("query"), "network": .s(n), "peer": .s(p)])
        }
    }

    var id: String {
        switch self {
        case .status: return "status"
        case .network(let n): return "net:\(n)"
        case .channel(let n, let id): return "chan:\(n):\(id)"
        case .query(let n, let p): return "query:\(n):\(p)"
        }
    }

    var network: String? {
        switch self {
        case .status: return nil
        case .network(let n), .channel(let n, _), .query(let n, _): return n
        }
    }

    var isChannel: Bool { if case .channel = self { return true } else { return false } }
    var isQuery: Bool { if case .query = self { return true } else { return false } }
    /// The network's own buffer: notices (joins, invites, devices, errors) and commands.
    var isNetwork: Bool { if case .network = self { return true } else { return false } }
    /// A channel or a conversation: somewhere messages are written.
    var isChat: Bool { isChannel || isQuery }
}

enum NotifyLevel: String, Codable, CaseIterable { case all, forYou = "for_you", quiet }

struct ReadPosition: Codable, Hashable {
    let seq: Int
    let atMs: Int
    let prevSeq: Int
    let prevAtMs: Int
}

struct BufferDTO: Codable, Hashable, Identifiable {
    let id: BufferRef
    var title: String
    var topic: String?
    var unread: Int
    var closed: Bool
    var inviteOnly: Bool
    /// The shared sidebar group ops set; the sidebar shows `section` instead.
    var group: String?
    /// My own section for a channel (SPEC §8.10), else its shared group; nil: the unnamed
    /// section at the top.
    var section: String?
    /// A channel's place in its network's sidebar (sections come out contiguous, in order).
    var sort: Int
    var mentions: Int
    var lastActivityMs: Int
    var forYou: Int
    var notify: NotifyLevel
    var read: ReadPosition
}

/// A server in use. `version` is its release from `/v2/info` (nil until read, or when the
/// server predates reporting it); older than the newest release means it needs updating.
struct ServerDTO: Codable, Hashable { let url: String; let ttlSecs: Int; let version: String? }

/// `check_update`: this build against the newest GitHub release.
struct UpdateCheck: Codable, Hashable {
    let current: String
    let latest: String?
    let url: String?
    let newer: Bool
}

struct NetworkDTO: Codable, Hashable, Identifiable {
    let id: String
    var name: String
    var serverUrl: String
    var myMember: String
    var myNick: String
    var myFingerprint: String
    var iAmOp: Bool
    var memberCount: Int
    /// The network's place in my order.
    var sort: Int
}

struct ChannelDTO: Codable, Hashable, Identifiable {
    var name: String
    var display: String
    var buffer: BufferRef?
    var topic: String
    var closed: Bool
    var joined: Bool
    var memberCount: Int?
    var iCreated: Bool
    var inviteOnly: Bool
    var group: String?
    var canManage: Bool
    var id: String { buffer?.id ?? "listed:\(name)" }
}

enum Compared: Codable, Hashable {
    case never, yes(atMs: Int), keyChanged(atMs: Int)
    private enum K: String, CodingKey { case state, atMs }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: K.self)
        switch try c.decode(String.self, forKey: .state) {
        case "yes": self = .yes(atMs: try c.decode(Int.self, forKey: .atMs))
        case "key_changed": self = .keyChanged(atMs: try c.decode(Int.self, forKey: .atMs))
        default: self = .never
        }
    }
    func encode(to encoder: Encoder) throws {}
}

struct MemberDTO: Codable, Hashable, Identifiable {
    let id: String
    var nick: String
    var op: Bool
    var fingerprint: String
    var isMe: Bool
    var compared: Compared
    /// Their picture's ID (SPEC §8.14), for `avatar_image`; nil for the default orca.
    /// Changes with the picture, so it keys the cache.
    var avatar: String?
}

enum LineKind: String, Codable { case privmsg, action, notice }
enum LineState: String, Codable { case sent, pending, failed }

struct ReactionDTO: Codable, Hashable { let emoji: String; let nicks: [String] }

struct FileDTO: Codable, Hashable {
    let name: String
    let mime: String
    let size: Int
    let cached: Bool
    let previewable: Bool
}

struct MemberChangeDTO: Codable, Hashable {
    let kind: String
    let member: String?
    let nick: String
    let me: Bool
    let actor: String?
    let actorNick: String?
    let reason: String?
    let canRead: Int?
    let inProgress: Bool
}

enum ForYouReason: Codable, Hashable {
    case direct, mention, highlight(String), replyToMe, followedThread(String)
    private enum K: String, CodingKey { case kind, word, root }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: K.self)
        switch try c.decode(String.self, forKey: .kind) {
        case "mention": self = .mention
        case "highlight": self = .highlight(try c.decode(String.self, forKey: .word))
        case "reply_to_me": self = .replyToMe
        case "followed_thread": self = .followedThread(try c.decode(String.self, forKey: .root))
        default: self = .direct
        }
    }
    func encode(to encoder: Encoder) throws {}

    var label: String {
        switch self {
        case .direct: return "direct message"
        case .mention: return "mentions you"
        case .highlight(let w): return "highlight: \(w)"
        case .replyToMe: return "replied to you"
        case .followedThread: return "thread you follow"
        }
    }
}

struct ChatLine: Codable, Hashable, Identifiable {
    var id: String?
    let buffer: BufferRef
    let from: String?
    var nick: String
    let tsMs: Int
    let kind: LineKind
    var text: String
    let replyTo: String?
    var replyCount: Int
    var edited: Bool
    var reactions: [ReactionDTO]
    let mine: Bool
    let mentionsMe: Bool
    let seq: Int
    var state: LineState
    var failure: String?
    var file: FileDTO?
    var change: MemberChangeDTO?
    var forYou: ForYouReason?

    /// Stable within a buffer: msgid when there is one, else the local sequence number.
    var key: String { id ?? "seq:\(seq)" }
    var date: Date { Date(timeIntervalSince1970: Double(tsMs) / 1000) }
}

struct ForYouItem: Codable, Hashable { let line: ChatLine; let reason: ForYouReason }

struct BufferCatchUp: Codable, Hashable {
    let buffer: BufferDTO
    let sinceSeq: Int
    let sinceMs: Int
    let newLines: Int
    let lines: [ChatLine]
    let more: Bool
}

struct CatchUpDTO: Codable, Hashable { let buffers: [BufferCatchUp]; let forYou: [ForYouItem] }

struct ThreadSummary: Codable, Hashable {
    let buffer: BufferRef
    let root: String
    let replies: Int
    let repliers: [String]
    let lastReplyMs: Int
    let newReplies: Int
    let following: Bool
}

/// What a bot says it is doing right now (`ActivityDto`, SPEC §8.13). `text` nil: cleared;
/// "": a plain "thinking…". `thread`: the root (64 hex) it is working in. Never stored.
struct ActivityDTO: Codable, Hashable {
    let buffer: BufferRef
    /// base64url.
    let member: String
    let nick: String
    let text: String?
    let thread: String?
    let expiresMs: Int

    /// "orcabot is thinking…" / "orcabot: searching email…".
    var label: String {
        guard var t = text?.trimmingCharacters(in: .whitespacesAndNewlines), !t.isEmpty else { return "\(nick) is thinking…" }
        if t.hasSuffix("…") || t.hasSuffix(".") { t.removeLast() }
        return "\(nick): \(t)…"
    }
}

struct MessagePathDTO: Codable, Hashable {
    let id: String
    let buffer: BufferRef
    let mine: Bool
    let state: LineState
    let failure: String?
    let writtenMs: Int
    let sentMs: Int?
    let serverUrl: String
    let ttlSecs: Int
    let heldUntilMs: Int
    let sealedFor: SealedForDTO
}

/// Who a message was sealed for: recorded on this device, a guess said to be one, or unknown.
/// Never today's members: someone added since can't open it.
struct SealedForDTO: Codable, Hashable {
    /// recorded | estimated | unknown | not_sealed
    let how: String
    /// Everyone but me, sorted.
    let names: [String]
    let changes: Int

    /// The names (nil when not known) and how sure they are, in words.
    var who: (names: String?, how: String) {
        let all = names + ["you"]
        let list = all.count <= 1 ? all.joined() : all.dropLast().joined(separator: ", ") + " and " + all.last!
        switch how {
        case "recorded":
            return (list, "Recorded on this device at the time.")
        case "estimated":
            let since = changes == 0
                ? "today's members, as this history shows nobody joining or leaving since"
                : changes == 1
                    ? "today's members with the one join or leave since undone"
                    : "today's members with the \(changes) joins and leaves since undone"
            return ("Probably \(list).", "Not recorded on this device: that's \(since), so it's wrong if this history is missing any.")
        case "not_sealed":
            return (nil, "Not sealed yet.")
        default:
            return (nil, "Not recorded on this device, and its history can't account for every join and leave since, so it can't say.")
        }
    }
}

struct HistoryPage: Codable { let lines: [ChatLine]; let before: Int? }

struct PendingJoinDTO: Codable, Hashable, Identifiable {
    let id: String
    let serverUrl: String
    let inviterFingerprint: String
    let nick: String
    let sinceMs: Int
    /// Adding this device with a device link (SPEC §3.2): the code to type on the other
    /// device, once it has answered.
    let linkCode: String?
}

/// A device waiting on one of my device links for its code (SPEC §3.2).
struct DeviceLinkRequestDTO: Codable, Hashable {
    let network: String
    let name: String
    let fingerprint: String
    let sinceMs: Int
}

/// One of my devices on a network (SPEC §3.2): `/device list`.
struct DeviceDTO: Codable, Hashable {
    let name: String
    let fingerprint: String
    let thisDevice: Bool
}

/// Account recovery (SPEC §3.3): `recovery_status`.
struct RecoveryStatusDTO: Codable, Hashable {
    let setUp: Bool
    let setUpMs: Int?
    let gating: Bool
    let keyCached: Bool
    let networks: [NetworkRecoveryDTO]
    /// Not set up and not declined: offer it, with "Don't ask again" (SPEC §3.3).
    let suggested: Bool
}

struct NetworkRecoveryDTO: Codable, Hashable, Identifiable {
    let network: String
    let name: String
    let bound: Bool
    let gating: Bool
    let waitingOn: [String]
    var id: String { network }
}

/// History one of my other devices gets from this one (SPEC §8.10), per network and device:
/// `history_transfers`, kept current by the `history_transfer` event. While one is `open`,
/// the other device is waiting on this one.
struct HistoryTransferDTO: Codable, Hashable, Identifiable {
    let network: String
    let device: String
    let fingerprint: String
    /// expected | pending | uploading | done | failed
    let state: String
    let error: String?
    let atMs: Int

    var id: String { "\(network)|\(fingerprint)" }
    var open: Bool { state == "expected" || state == "pending" || state == "uploading" }
}

struct InviteDTO: Codable, Hashable, Identifiable {
    let id: String
    let createdMs: Int
    let used: Bool
    let note: String?
}

struct ConnectivityDTO: Codable, Hashable {
    let url: String
    let online: Bool
    let sinceMs: Int
    let lastOkMs: Int?
    let queued: Int
    let nextRetryMs: Int?
}

struct DevMailbox: Codable, Hashable { let inner: String; let stored: String; let cursor: Int }
struct DevMember: Codable, Hashable { let member: String; let nick: String; let fingerprint: String; let op: Bool; let me: Bool }
struct DevGroup: Codable, Hashable {
    let buffer: BufferRef
    let title: String
    let kind: String
    let groupId: String
    let epoch: Int
    let members: Int
    let mailbox: DevMailbox
}
struct DevNetworkDTO: Codable, Hashable {
    let networkId: String
    let name: String
    let serverUrl: String
    let serverNetwork: String
    let generation: Int
    let epoch: Int
    let myMember: String
    let myFingerprint: String
    let writeKeyId: String
    let keyRegistered: Bool
    let networkMailbox: DevMailbox
    let members: [DevMember]
    let groups: [DevGroup]
}

/// From the iOS bridge (crates/rainshadow-ffi/src/state.rs `AppInfo`).
struct AppInfo: Codable, Equatable {
    enum Phase: String, Codable { case setup, locked, running, error }
    let version: String
    let phase: Phase
    let startupError: String?
    let biometricUnlock: Bool
    let biometricAvailable: Bool
    let biometricUnavailableReason: String?
    let minPasscodeLen: Int
}

/// Core events (`EventDto`, tagged by `type`). Unknown types decode as `.other`.
enum CoreEvent: Decodable {
    case line(ChatLine)
    case lineUpdated(ChatLine)
    case lineRemoved(buffer: BufferRef, id: String)
    case bufferOpened(BufferDTO)
    case bufferUpdated(BufferDTO)
    case bufferClosed(BufferRef)
    case bufferRenamed(from: BufferRef, to: BufferDTO)
    case topic(buffer: BufferRef, topic: String, by: String?)
    case membersChanged(BufferRef)
    case networkJoined(NetworkDTO)
    case networkUpdated(NetworkDTO)
    case networkLeft(String)
    case directoryChanged(String)
    case status(buffer: BufferRef, text: String)
    case error(buffer: BufferRef?, text: String)
    case connectivity(serverUrl: String, online: Bool, queued: Int)
    case serverUpdated(ServerDTO)
    case threadUpdated(ThreadSummary)
    case activity(ActivityDTO)
    case comparedKeyChanged(network: String, nick: String)
    case pushKeysChanged
    case historyTransfer(HistoryTransferDTO)
    case deviceLinkRequest(DeviceLinkRequestDTO)
    case deviceLinkCode(String)
    case recoverySuggested
    /// Someone was admitted on my invite: `nick` is what they asked for, `shownAs` how the
    /// roster shows them now (short hex until their nick arrives), fingerprints grouped.
    case inviteAdmitted(network: String, nick: String, shownAs: String, fingerprint: String, myFingerprint: String)
    case resync
    case other

    private enum K: String, CodingKey {
        case type, line, buffer, from, to, topic, by, network, text, serverUrl, online, queued, id, thread, nick, transfer, server
        case request, code, shownAs, fingerprint, myFingerprint, activity
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: K.self)
        switch try c.decode(String.self, forKey: .type) {
        case "line": self = .line(try c.decode(ChatLine.self, forKey: .line))
        case "line_updated", "seam_updated": self = .lineUpdated(try c.decode(ChatLine.self, forKey: .line))
        case "line_removed":
            self = .lineRemoved(buffer: try c.decode(BufferRef.self, forKey: .buffer), id: try c.decode(String.self, forKey: .id))
        case "buffer_opened": self = .bufferOpened(try c.decode(BufferDTO.self, forKey: .buffer))
        case "buffer_updated": self = .bufferUpdated(try c.decode(BufferDTO.self, forKey: .buffer))
        case "buffer_closed": self = .bufferClosed(try c.decode(BufferRef.self, forKey: .buffer))
        case "buffer_renamed":
            self = .bufferRenamed(from: try c.decode(BufferRef.self, forKey: .from), to: try c.decode(BufferDTO.self, forKey: .to))
        case "topic":
            self = .topic(buffer: try c.decode(BufferRef.self, forKey: .buffer), topic: try c.decode(String.self, forKey: .topic),
                          by: try c.decodeIfPresent(String.self, forKey: .by))
        case "members_changed": self = .membersChanged(try c.decode(BufferRef.self, forKey: .buffer))
        case "network_joined": self = .networkJoined(try c.decode(NetworkDTO.self, forKey: .network))
        case "network_updated": self = .networkUpdated(try c.decode(NetworkDTO.self, forKey: .network))
        case "network_left": self = .networkLeft(try c.decode(String.self, forKey: .network))
        case "directory_changed": self = .directoryChanged(try c.decode(String.self, forKey: .network))
        case "status":
            self = .status(buffer: try c.decode(BufferRef.self, forKey: .buffer), text: try c.decode(String.self, forKey: .text))
        case "error":
            self = .error(buffer: try c.decodeIfPresent(BufferRef.self, forKey: .buffer), text: try c.decode(String.self, forKey: .text))
        case "connectivity":
            self = .connectivity(serverUrl: try c.decode(String.self, forKey: .serverUrl), online: try c.decode(Bool.self, forKey: .online),
                                 queued: try c.decode(Int.self, forKey: .queued))
        case "server_updated": self = .serverUpdated(try c.decode(ServerDTO.self, forKey: .server))
        case "thread_updated": self = .threadUpdated(try c.decode(ThreadSummary.self, forKey: .thread))
        case "activity": self = .activity(try c.decode(ActivityDTO.self, forKey: .activity))
        case "compared_key_changed":
            self = .comparedKeyChanged(network: try c.decode(String.self, forKey: .network), nick: try c.decode(String.self, forKey: .nick))
        case "push_keys_changed": self = .pushKeysChanged
        case "history_transfer": self = .historyTransfer(try c.decode(HistoryTransferDTO.self, forKey: .transfer))
        case "device_link_request": self = .deviceLinkRequest(try c.decode(DeviceLinkRequestDTO.self, forKey: .request))
        case "device_link_code": self = .deviceLinkCode(try c.decode(String.self, forKey: .code))
        case "recovery_suggested": self = .recoverySuggested
        case "invite_admitted":
            self = .inviteAdmitted(network: try c.decode(String.self, forKey: .network), nick: try c.decode(String.self, forKey: .nick),
                                   shownAs: try c.decode(String.self, forKey: .shownAs), fingerprint: try c.decode(String.self, forKey: .fingerprint),
                                   myFingerprint: try c.decode(String.self, forKey: .myFingerprint))
        case "resync", "history_changed": self = .resync
        default: self = .other
        }
    }
}

/// `/command` parsed by the shared Rust parser (`rainshadow_commands::Command`):
/// `{"kind": "...", "args": ...}`. Only the kind and raw args are needed here.
struct ParsedCommand: Decodable {
    let kind: String
    let args: AnyJSON?
}

/// Loosely typed JSON, for command arguments.
enum AnyJSON: Decodable {
    case string(String), bool(Bool), number(Double), array([AnyJSON]), object([String: AnyJSON]), null

    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .null }
        else if let v = try? c.decode(Bool.self) { self = .bool(v) }
        else if let v = try? c.decode(Double.self) { self = .number(v) }
        else if let v = try? c.decode(String.self) { self = .string(v) }
        else if let v = try? c.decode([AnyJSON].self) { self = .array(v) }
        else { self = .object(try c.decode([String: AnyJSON].self)) }
    }

    var string: String? { if case .string(let s) = self { return s } else { return nil } }
    var bool: Bool? { if case .bool(let b) = self { return b } else { return nil } }
    var int: Int? { if case .number(let n) = self { return Int(n) } else { return nil } }
    subscript(key: String) -> AnyJSON? { if case .object(let o) = self { return o[key] } else { return nil } }
}
