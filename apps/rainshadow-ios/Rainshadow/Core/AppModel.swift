// App state rendered from core queries plus events (GUI.md §2.4: re-query on structural
// events, apply line events incrementally). Main-actor only.

import Foundation
import LocalAuthentication
import Observation
import SwiftUI
import UserNotifications

@MainActor
@Observable
final class AppModel {
    // ----- lifecycle -----
    private(set) var info: AppInfo?
    private(set) var booted = false
    /// The last lock-screen / setup error, shown inline.
    var authError: String?
    var busy = false

    // ----- state (empty whenever locked) -----
    private(set) var networks: [NetworkDTO] = []
    private(set) var buffers: [String: BufferDTO] = [:]
    private(set) var lines: [String: [ChatLine]] = [:]
    /// Paging cursor per buffer: `nil` once the start of history is loaded.
    private(set) var older: [String: Int?] = [:]
    private(set) var offline: [String: (queued: Int, since: Date)] = [:]
    /// The servers the networks use, with the release each runs (from `/v2/info`).
    private(set) var servers: [ServerDTO] = []
    private(set) var pendingJoins: [PendingJoinDTO] = []
    /// History owed to / sent to my other devices from this one, this run (SPEC §8.10).
    private(set) var historyTransfers: [HistoryTransferDTO] = []
    /// Still going out: the other device is waiting on this one.
    var historyOwed: [HistoryTransferDTO] { historyTransfers.filter(\.open) }
    /// Bumped on `members_changed` / `directory_changed` so open views re-query.
    private(set) var membersVersion: [String: Int] = [:]
    private(set) var directoryVersion: [String: Int] = [:]
    /// Bumped on any thread-relevant line event, so an open thread re-queries.
    private(set) var threadVersion = 0
    /// A transient notice ("You were removed from #x", background errors).
    var toast: String?
    /// The buffer on screen, so its lines are marked read as they arrive.
    var visibleBuffer: BufferRef?

    /// Shows IDs, epochs and mailboxes (SPEC §10.1; never secrets). Not sensitive, so plain
    /// UserDefaults.
    var devMode = UserDefaults.standard.bool(forKey: "devMode") {
        didSet { UserDefaults.standard.set(devMode, forKey: "devMode") }
    }
    private(set) var pollMs = UserDefaults.standard.object(forKey: "pollMs") as? Int ?? 2000 {
        didSet { UserDefaults.standard.set(pollMs, forKey: "pollMs") }
    }
    /// Ask GitHub for the newest release (the only request that goes anywhere but a server).
    var checkUpdates = UserDefaults.standard.object(forKey: "checkUpdates") as? Bool ?? true {
        didSet {
            UserDefaults.standard.set(checkUpdates, forKey: "checkUpdates")
            if checkUpdates { Task { await checkForUpdate(force: true) } } else { update = nil }
        }
    }

    // ----- updates -----

    /// A newer release than this build (TestFlight has it).
    private(set) var update: UpdateCheck?
    /// The newest release the last check found, newer than this build or not. Every push
    /// releases everything under one version, so a server older than this needs updating.
    private(set) var latestRelease: String?
    private var lastUpdateCheck: Date?
    private static let updateEvery: TimeInterval = 6 * 3600

    /// Ask GitHub (through the core) at most every 6 hours: after unlock, on return to the
    /// foreground, and on a timer while unlocked. Release builds only.
    func checkForUpdate(force: Bool = false) async {
        guard checkUpdates else { return }
        #if DEBUG
        guard force else { return }
        #endif
        if !force, let last = lastUpdateCheck, Date().timeIntervalSince(last) < Self.updateEvery { return }
        lastUpdateCheck = Date()
        guard let r: UpdateCheck = try? await core.call("check_update") else { return }
        if let l = r.latest { latestRelease = l }
        update = r.newer ? r : nil
    }

    /// What a network's server runs (nil until read, or when it predates reporting it).
    func serverVersion(_ url: String?) -> String? { servers.first { $0.url == url }?.version }

    /// The release a server should move to when the newest release is newer than what it
    /// runs; nil when it's current or either version is unknown.
    func serverUpdate(_ url: String?) -> String? {
        guard let v = serverVersion(url), let latest = latestRelease, Fmt.isNewer(latest, than: v) else { return nil }
        return latest
    }

    private let core = Core.shared

    var phase: AppInfo.Phase? { info?.phase }

    func boot() async {
        guard !booted else { return }
        booted = true
        Platform.cleanExports()
        let dir = Platform.dataDir()
        core.start(dataDir: dir, pollMs: UInt64(pollMs)) { data in
            // Rust thread → main queue, FIFO, so events apply in order.
            guard let ev = try? Core.decoder.decode(CoreEvent.self, from: data) else { return }
            DispatchQueue.main.async {
                MainActor.assumeIsolated { AppModel.current?.apply(ev) }
            }
        }
        AppModel.current = self
        bootPush()
        await refreshInfo()
        // Instances stay open a long time: re-ask while unlocked, not only at unlock.
        Task { [weak self] in
            while let self {
                try? await Task.sleep(for: .seconds(Self.updateEvery))
                if self.live, self.phase == .running { await self.checkForUpdate() }
            }
        }
    }

    /// Events go to the one live model.
    nonisolated(unsafe) static weak var current: AppModel?

    func refreshInfo() async {
        info = try? await core.call("app_info")
    }

    // ----- setup, unlock, lock -----

    func setup(passcode: String, enableBiometric: Bool) async {
        await auth { [self] in
            self.info = try await self.core.call("setup", ["passcode": .s(passcode)])
            if enableBiometric, self.biometricOffered {
                // Failing here (e.g. no Face ID enrolled) isn't fatal: the passcode works.
                if let i: AppInfo = try? await self.core.call("set_biometric", ["enabled": .b(true)]) { self.info = i }
            }
        }
    }

    func unlock(passcode: String) async {
        await auth { [self] in self.info = try await self.core.call("unlock", ["passcode": .s(passcode)]) }
    }

    /// Face ID can be set up: the Keychain accepts biometry-bound items here *and*
    /// LocalAuthentication confirms biometrics are enrolled. The second check matters: the
    /// simulator stores (and returns) biometry-bound items without any prompt.
    var biometricOffered: Bool { info?.biometricAvailable == true && Self.biometryEnrolled }
    /// Offer Face ID on the lock screen.
    var biometricReady: Bool { info?.biometricUnlock == true && Self.biometryEnrolled }

    static var biometryEnrolled: Bool {
        LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
    }

    func unlockBiometric() async {
        guard biometricReady else { return }
        await auth { [self] in self.info = try await self.core.call("unlock_biometric") }
    }

    private func auth(_ f: @escaping () async throws -> Void) async {
        busy = true
        authError = nil
        defer { busy = false }
        let gen = lockGen
        do {
            try await f()
            // Locked while this was running: whatever it returned is stale.
            if gen != lockGen {
                await refreshInfo()
                return
            }
            if phase == .running {
                live = true
                Platform.harden(Platform.dataDir())
                await reloadAll()
                await syncPush()
                await checkForUpdate()
            }
        } catch let e as CoreError {
            if gen != lockGen { return }
            authError = e.kind == "wrong_passcode" ? "That passcode isn't right." : e.message
        } catch {
            authError = error.localizedDescription
        }
    }

    /// Stop the core (dropping the data key) and forget everything decrypted.
    func lock() async {
        live = false
        lockGen &+= 1
        wipeMemory()
        do {
            info = try await core.call("lock")
        } catch {
            NSLog("rainshadow: lock failed: %@", String(describing: error))
        }
        // Anything a reload in flight brought back while the core was stopping.
        wipeMemory()
    }

    /// Core events and reloads are applied only between an unlock and the next lock.
    private var live = false
    /// Bumped by every lock: results of calls that started before it are dropped.
    private(set) var lockGen = 0

    private func wipeMemory() {
        networks = []
        servers = []
        buffers = [:]
        lines = [:]
        older = [:]
        offline = [:]
        pendingJoins = []
        historyTransfers = []
        toast = nil
        visibleBuffer = nil
        ImageCache.clear()
        Platform.cleanExports()
    }

    func eraseAll(passcode: String) async throws {
        let i: AppInfo = try await core.call("erase_all", ["passcode": .s(passcode)])
        live = false
        lockGen &+= 1
        wipeMemory()
        info = i
        NotifyKeys.clear()
        pushWanted = false
        UIApplication.shared.unregisterForRemoteNotifications()
    }

    // ----- notifications (SPEC §8.9) -----

    /// The user turned notifications on (not a secret: plain UserDefaults, so it's known
    /// while locked). `pushOn` says whether the core actually publishes caps.
    private(set) var pushWanted = UserDefaults.standard.bool(forKey: "pushWanted") {
        didSet { UserDefaults.standard.set(pushWanted, forKey: "pushWanted") }
    }
    private(set) var pushOn = false
    /// `activity` | `where` | `full`.
    private(set) var pushTier = UserDefaults.standard.string(forKey: "pushTier") ?? "activity" {
        didSet { UserDefaults.standard.set(pushTier, forKey: "pushTier") }
    }
    /// `direct` | `all`.
    private(set) var pushLevel = UserDefaults.standard.string(forKey: "pushLevel") ?? "direct" {
        didSet { UserDefaults.standard.set(pushLevel, forKey: "pushLevel") }
    }
    /// The APNs token, once iOS hands it over (every launch; may arrive while locked).
    private var pushToken: String?
    var pushAvailable: Bool { PushConfig.current != nil }

    private func bootPush() {
        guard let cfg = PushConfig.current else { return }
        // This device wakes others through the same relay, even with its own push off.
        Task { try? await core.run("set_push_relays", ["relays": .a([.s(cfg.relayURL)])]) }
        if pushWanted { UIApplication.shared.registerForRemoteNotifications() }
    }

    func gotPushToken(_ hex: String) {
        pushToken = hex
        Task { await syncPush() }
    }

    func pushRegistrationFailed() {
        if pushWanted { toast = "iOS couldn't set up notifications for rainshadow right now." }
    }

    /// Bring the core's push settings in line with what the user wants, then copy the
    /// notify keys to the keychain for the extension. Runs after every unlock.
    func syncPush() async {
        guard live, phase == .running else { return }
        if pushWanted, let token = pushToken, let cfg = PushConfig.current {
            let s: [String: J] = [
                "relayUrl": .s(cfg.relayURL), "relayKeyId": .i(cfg.keyID), "relayPublicKey": .s(cfg.relayKey),
                "apnsToken": .s(token), "apnsEnv": .s(cfg.apnsEnv), "tier": .s(pushTier), "level": .s(pushLevel),
            ]
            do { try await core.run("set_push", ["settings": .o(s)]) } catch { toast = error.localizedDescription }
        } else if !pushWanted {
            try? await core.run("set_push", ["settings": .null])
        }
        let status: PushStatus? = try? await core.call("push_settings")
        pushOn = status?.enabled ?? false
        await syncNotifyKeys()
    }

    private func syncNotifyKeys() async {
        guard live, let keys: [NotifyKey] = try? await core.call("push_notify_keys") else { return }
        NotifyKeys.save(keys)
    }

    func setPushWanted(_ on: Bool) async {
        if on {
            let center = UNUserNotificationCenter.current()
            let granted = (try? await center.requestAuthorization(options: [.alert, .sound])) ?? false
            guard granted else {
                toast = "Notifications are off for rainshadow in iOS Settings."
                return
            }
            pushWanted = true
            UIApplication.shared.registerForRemoteNotifications()
            await syncPush()
        } else {
            pushWanted = false
            await syncPush()
            UIApplication.shared.unregisterForRemoteNotifications()
        }
    }

    func setPushTier(_ tier: String) async {
        pushTier = tier
        await syncPush()
    }

    func setPushLevel(_ level: String) async {
        pushLevel = level
        await syncPush()
    }

    func changePasscode(old: String, new: String) async throws {
        info = try await core.call("change_passcode", ["old": .s(old), "new": .s(new)])
    }

    func setBiometric(_ on: Bool) async throws {
        if on && !biometricOffered {
            throw CoreError(kind: "biometric", message: "Set up Face ID in iOS Settings first.")
        }
        info = try await core.call("set_biometric", ["enabled": .b(on)])
    }

    func setPollMs(_ ms: Int) async {
        pollMs = ms
        _ = try? await core.raw("set_poll_ms", ["ms": .i(ms)])
    }

    // ----- loading -----

    func reloadAll() async {
        guard live, phase == .running else { return }
        async let n: [NetworkDTO] = core.call("networks")
        async let b: [BufferDTO] = core.call("buffers")
        async let c: [ConnectivityDTO] = core.call("connectivity")
        async let p: [PendingJoinDTO] = core.call("pending_joins")
        async let h: [HistoryTransferDTO] = core.call("history_transfers")
        async let s: [ServerDTO] = core.call("servers")
        let gen = lockGen
        let (nets, bufs, conn, joins, hist, srv) = (try? await n, try? await b, try? await c, try? await p, try? await h, try? await s)
        guard live, gen == lockGen else { return }
        historyTransfers = hist ?? []
        servers = srv ?? []
        networks = nets ?? []
        buffers = Dictionary((bufs ?? []).map { ($0.id.id, $0) }, uniquingKeysWith: { _, x in x })
        offline = [:]
        for s in conn ?? [] where !s.online {
            offline[s.url] = (s.queued, Date(timeIntervalSince1970: Double(s.sinceMs) / 1000))
        }
        pendingJoins = joins ?? []
        // Loaded buffers: reload their newest page.
        for key in Array(lines.keys) {
            if let b = buffers[key]?.id { await loadNewest(b) } else { lines[key] = nil }
        }
    }

    func refreshPendingJoins() async {
        pendingJoins = (try? await core.call("pending_joins")) ?? pendingJoins
    }

    func loadNewest(_ b: BufferRef) async {
        let gen = lockGen
        guard let page: HistoryPage = try? await core.call("history_before", ["buffer": b.json, "limit": .i(100)]),
              live, gen == lockGen else { return }
        lines[b.id] = page.lines
        older[b.id] = page.before
    }

    func loadIfNeeded(_ b: BufferRef) async {
        if lines[b.id] == nil { await loadNewest(b) }
    }

    func loadOlder(_ b: BufferRef) async {
        guard let cursor = older[b.id] ?? nil else { return }
        let gen = lockGen
        guard let page: HistoryPage = try? await core.call("history_before", ["buffer": b.json, "before": .i(cursor), "limit": .i(100)]),
              live, gen == lockGen else { return }
        let have = Set((lines[b.id] ?? []).map(\.key))
        lines[b.id] = page.lines.filter { !have.contains($0.key) } + (lines[b.id] ?? [])
        older[b.id] = page.before
    }

    func hasOlder(_ b: BufferRef) -> Bool { (older[b.id] ?? nil) != nil }

    func markRead(_ b: BufferRef) {
        guard let buf = buffers[b.id], buf.unread > 0 || buf.mentions > 0 || buf.forYou > 0 else { return }
        Task { try? await core.run("mark_read", ["buffer": b.json]) }
    }

    // ----- derived -----

    func network(_ id: String?) -> NetworkDTO? { networks.first { $0.id == id } }

    /// Channels of a network, by group then name; queries by last activity.
    func channels(of net: String) -> [BufferDTO] {
        buffers.values.filter { $0.id.isChannel && $0.id.network == net && !$0.closed }
            .sorted { ($0.group ?? "", $0.title.lowercased()) < ($1.group ?? "", $1.title.lowercased()) }
    }

    func queries(of net: String) -> [BufferDTO] {
        buffers.values.filter { $0.id.isQuery && $0.id.network == net && !$0.closed }
            .sorted { $0.lastActivityMs > $1.lastActivityMs }
    }

    /// The network's own buffer: what the network and its server have to say (joins,
    /// invites accepted, devices, history sent, errors), and where commands go.
    func networkBuffer(of net: String) -> BufferDTO? { buffers[BufferRef.network(network: net).id] }

    var forYouTotal: Int { buffers.values.reduce(0) { $0 + $1.forYou } }

    func line(_ b: BufferRef, id: String) -> ChatLine? { lines[b.id]?.first { $0.id == id } }

    // ----- events -----

    func apply(_ ev: CoreEvent) {
        guard live, phase == .running else { return }
        switch ev {
        case .line(let l):
            if lines[l.buffer.id] != nil { upsert(l, append: true) }
            if l.replyTo != nil { threadVersion &+= 1 }
            if visibleBuffer == l.buffer { markRead(l.buffer) }
        case .lineUpdated(let l):
            upsert(l, append: false)
            threadVersion &+= 1
        case .lineRemoved(let b, let id):
            lines[b.id]?.removeAll { $0.id == id }
            threadVersion &+= 1
        case .bufferOpened(let b), .bufferUpdated(let b):
            buffers[b.id.id] = b
        case .bufferClosed(let b):
            buffers[b.id] = nil
            lines[b.id] = nil
            if visibleBuffer == b { visibleBuffer = nil }
        case .bufferRenamed(let from, let to):
            buffers[from.id] = nil
            buffers[to.id.id] = to
        case .topic(let b, let topic, _):
            buffers[b.id]?.topic = topic
        case .membersChanged(let b):
            membersVersion[b.id, default: 0] &+= 1
            if let n = b.network { membersVersion["net:\(n)", default: 0] &+= 1 }
        case .networkJoined(let n), .networkUpdated(let n):
            if let i = networks.firstIndex(where: { $0.id == n.id }) { networks[i] = n } else { networks.append(n) }
            if case .networkJoined = ev { Task { await refreshPendingJoins() } }
        case .networkLeft(let id):
            networks.removeAll { $0.id == id }
            for (k, b) in buffers where b.id.network == id { buffers[k] = nil; lines[k] = nil }
        case .directoryChanged(let n):
            directoryVersion[n, default: 0] &+= 1
        case .status(let b, let text):
            // Into the buffer it's for when that one is loaded (the network buffer, as on the
            // desktop); the client-wide status buffer has no screen here, so a toast.
            if !notice(text, in: b) { toast = text }
        case .error(let b, let text):
            if let b { _ = notice(text, in: b) }
            toast = text
        case .connectivity(let url, let online, let queued):
            if online { offline[url] = nil } else { offline[url] = (queued, offline[url]?.since ?? Date()) }
        case .serverUpdated(let s):
            if let i = servers.firstIndex(where: { $0.url == s.url }) { servers[i] = s } else { servers.append(s) }
        case .threadUpdated:
            threadVersion &+= 1
        case .comparedKeyChanged(_, let nick):
            toast = "\(nick)'s key changed since you compared fingerprints. Compare again before trusting it."
        case .pushKeysChanged:
            Task { await syncNotifyKeys() }
        case .historyTransfer(let t):
            if let i = historyTransfers.firstIndex(where: { $0.id == t.id }) { historyTransfers[i] = t } else { historyTransfers.append(t) }
        case .resync:
            Task { await reloadAll() }
        case .other:
            break
        }
    }

    /// A local notice line, as the desktop's `--` lines: the core doesn't store it, so it
    /// lasts until the buffer reloads. False when the buffer isn't loaded.
    private func notice(_ text: String, in b: BufferRef) -> Bool {
        guard var arr = lines[b.id] else { return false }
        localSeq -= 1
        arr.append(ChatLine(
            id: nil, buffer: b, from: nil, nick: "--", tsMs: Int(Date().timeIntervalSince1970 * 1000), kind: .notice,
            text: text, replyTo: nil, replyCount: 0, edited: false, reactions: [], mine: true, mentionsMe: false,
            seq: localSeq, state: .sent, failure: nil, file: nil, change: nil, forYou: nil))
        lines[b.id] = arr
        return true
    }

    /// Negative, so a local notice never shares a key with a stored line.
    private var localSeq = 0

    private func upsert(_ l: ChatLine, append: Bool) {
        guard var arr = lines[l.buffer.id] else { return }
        if let i = arr.lastIndex(where: { $0.key == l.key || ($0.seq == l.seq && $0.id == nil) }) {
            arr[i] = l
        } else if append {
            arr.append(l)
        } else {
            return
        }
        lines[l.buffer.id] = arr
    }

    // ----- actions (thin wrappers; views call core directly for one-offs) -----

    func send(_ b: BufferRef, text: String, replyTo: String? = nil, action: Bool = false) async throws {
        try await core.run(action ? "send_action" : "send", ["buffer": b.json, "text": .s(text), "replyTo": .opt(replyTo)])
    }

    /// `/join #name [secret]`: a secret channel is always new; an open one is joined if it
    /// exists, else created (as in the other clients).
    func joinOrCreate(network: String, name: String, secret: Bool) async throws -> BufferRef {
        let n = name.hasPrefix("#") ? name : "#" + name
        if secret {
            return try await core.call("create_channel", ["network": .s(network), "name": .s(n), "closed": .b(true)])
        }
        do {
            return try await core.call("join_channel", ["network": .s(network), "name": .s(n)])
        } catch let e as CoreError where e.kind == "no_such_channel" {
            return try await core.call("create_channel", ["network": .s(network), "name": .s(n), "closed": .b(false)])
        }
    }

    func react(_ l: ChatLine, emoji: String) async {
        guard let id = l.id else { return }
        let mine = l.reactions.first { $0.emoji == emoji }?.nicks.contains(network(l.buffer.network)?.myNick ?? "") ?? false
        do {
            try await core.run("react", ["buffer": l.buffer.json, "target": .s(id), "emoji": .s(emoji), "remove": .b(mine)])
        } catch { toast = error.localizedDescription }
    }
}
