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
    /// Bots' activity lines (SPEC §8.13), latest per member, by buffer id then member.
    /// Memory only; the core sends a clear when one lapses.
    private(set) var activity: [String: [String: ActivityDTO]] = [:]
    /// Members' picture IDs (SPEC §8.14) per network, by member ID (base64url, as a line's
    /// `from`); members with the default orca are absent. Loaded when a chat opens, then
    /// kept current on `members_changed`.
    private(set) var memberAvatars: [String: [String: String]] = [:]
    /// My picture's ID (one for every network), nil for the default.
    private(set) var myAvatar: String?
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
            var secret = Core.passcodeBytes(passcode)
            self.info = try await self.core.callSecret("setup", secret: &secret)
            if enableBiometric, self.biometricOffered {
                // Failing here (e.g. no Face ID enrolled) isn't fatal: the passcode works.
                if let i: AppInfo = try? await self.core.call("set_biometric", ["enabled": .b(true)]) { self.info = i }
            }
        }
    }

    func unlock(passcode: String) async {
        await auth { [self] in
            var secret = Core.passcodeBytes(passcode)
            self.info = try await self.core.callSecret("unlock", secret: &secret)
        }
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
                if deviceLinkRunning { watchDeviceLink() } else { syncIdleTimer() }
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
        deviceLinkWatch?.cancel()
        syncIdleTimer()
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
        activity = [:]
        memberAvatars = [:]
        memberLoads = []
        memberReloads = []
        myAvatar = nil
        toast = nil
        visibleBuffer = nil
        ImageCache.clear()
        AvatarCache.clear()
        Platform.cleanExports()
    }

    func eraseAll(passcode: String) async throws {
        var secret = Core.passcodeBytes(passcode)
        let i: AppInfo = try await core.callSecret("erase_all", secret: &secret)
        live = false
        lockGen &+= 1
        wipeMemory()
        info = i
        NotifyKeys.clear()
        pushWanted = false
        UIApplication.shared.unregisterForRemoteNotifications()
    }

    // ----- adding another device (SPEC §3.2) -----

    /// A device link made this run and what follows it: the link until the new device is
    /// in, then the history going out to it (one transfer per network, SPEC §8.10). Owned
    /// here rather than by the sheet, so it outlives the sheet: a banner on the home screen
    /// follows it, the screen stays awake while it runs, and it picks up again after an
    /// unlock (the link lives in the core; this only watches).
    struct DeviceLink {
        /// How long a device link works (core: 30 minutes, single use).
        static let goodFor: TimeInterval = 30 * 60
        let network: String
        /// The link while it's out; nil once the new device is in or the link ran out.
        var link: String?
        let madeAt: Date
        /// Fingerprints I had when the link was made; nil until the first list arrives.
        var before: Set<String>?
        var arrived: DeviceDTO?
        var arrivedAt: Date?
        /// Transfers already there when the link was made: not this link's.
        let transfersBefore: Set<String>
        /// Ran out before anything scanned or pasted it.
        var expired: Bool { arrived == nil && link == nil }
    }
    private(set) var deviceLink: DeviceLink?
    private var deviceLinkWatch: Task<Void, Never>?
    /// Bumped by every look at the device list, so views re-read the time-based state below.
    private(set) var deviceLinkTick = 0

    /// This link's history transfers.
    var deviceLinkTransfers: [HistoryTransferDTO] {
        guard let dl = deviceLink else { return [] }
        return historyTransfers.filter { !dl.transfersBefore.contains($0.id) }
    }
    /// The new device is in but still waiting on this one. Right after it arrives the first
    /// transfer may not have been reported yet: that counts as owed for a minute, so "done"
    /// never flashes (and no longer, so a transfer the core forgot over a lock doesn't hold
    /// this forever).
    var deviceLinkOwed: Bool {
        _ = deviceLinkTick
        guard let dl = deviceLink, let at = dl.arrivedAt else { return false }
        let ts = deviceLinkTransfers
        if ts.contains(where: \.open) { return true }
        return ts.isEmpty && Date().timeIntervalSince(at) < 60
    }
    /// Something is still happening: the link is out, or history is going to the new device.
    var deviceLinkRunning: Bool {
        guard let dl = deviceLink else { return false }
        return dl.link != nil || deviceLinkOwed
    }

    /// `/device link`: make a link on `network` and follow what happens to it. A link that's
    /// still running (out, or sending history) is kept unless `fresh`; a finished or run-out
    /// one is replaced.
    func startDeviceLink(network: String, fresh: Bool = false) async throws {
        if !fresh, deviceLinkRunning { return }
        deviceLinkWatch?.cancel()
        let before = ((try? await core.call("devices", ["network": .s(network)]) as [DeviceDTO]?).map { Set($0.map(\.fingerprint)) })
        let link: String = try await core.call("create_device_link", ["network": .s(network)])
        deviceLink = DeviceLink(network: network, link: link, madeAt: Date(), before: before, transfersBefore: Set(historyTransfers.map(\.id)))
        watchDeviceLink()
    }

    /// Devices waiting on my device links for their code (SPEC §3.2); a link adds nobody
    /// until the code the new device shows is typed here.
    private(set) var deviceLinkRequests: [DeviceLinkRequestDTO] = []

    func refreshDeviceLinkRequests() async {
        deviceLinkRequests = (try? await core.call("device_link_requests")) ?? deviceLinkRequests
    }

    /// `/device confirm <code>`: let in the device that shows `code`.
    func confirmDeviceLink(code: String) async throws {
        let _: String = try await core.call("confirm_device_link", ["code": .s(code)])
        await refreshDeviceLinkRequests()
    }

    /// A network was made or joined without a recovery key (SPEC §3.3): the home screen
    /// offers the recovery sheet once.
    var recoverySuggested = false

    /// Forget a finished (or run-out) link; the banner goes. The core keeps answering the
    /// new device regardless.
    func clearDeviceLink() {
        deviceLinkWatch?.cancel()
        deviceLink = nil
        syncIdleTimer()
    }

    /// Watch my device list for the new one (every 2 s, like the desktop sheet). The core
    /// admits it on its own; this only notices, then follows the history out until it's done.
    private func watchDeviceLink() {
        deviceLinkWatch?.cancel()
        syncIdleTimer()
        deviceLinkWatch = Task { [weak self] in
            while let self, !Task.isCancelled, self.live, var dl = self.deviceLink {
                let gen = self.lockGen
                if let ds: [DeviceDTO] = try? await self.core.call("devices", ["network": .s(dl.network)]) {
                    // Locked, or replaced by a newer link, meanwhile: this watch is over.
                    guard !Task.isCancelled, gen == self.lockGen, self.deviceLink?.madeAt == dl.madeAt else { return }
                    if dl.before == nil {
                        dl.before = Set(ds.map(\.fingerprint))
                    } else if dl.arrived == nil, let b = dl.before,
                              let new = ds.first(where: { !$0.thisDevice && !b.contains($0.fingerprint) }) {
                        dl.arrived = new
                        dl.arrivedAt = Date()
                        dl.link = nil
                    }
                    if let a = dl.arrived {
                        // its name can follow a moment after the device itself
                        dl.arrived = ds.first { $0.fingerprint == a.fingerprint } ?? a
                    }
                }
                if dl.arrived == nil, dl.link != nil, Date().timeIntervalSince(dl.madeAt) >= DeviceLink.goodFor { dl.link = nil }
                self.deviceLink = dl
                self.deviceLinkTick &+= 1
                self.syncIdleTimer()
                if !self.deviceLinkRunning { return }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    /// The screen stays on while a device link is running: iOS auto-lock would send the
    /// app to the background, which locks it and stops the core, leaving the new device
    /// waiting (issue #1). Off again the moment it's done, or the app locks.
    private func syncIdleTimer() {
        UIApplication.shared.isIdleTimerDisabled = live && phase == .running && deviceLinkRunning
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
        // The app is open and shows what arrived: the lock screen's entries have done their
        // job, and the collapsed entry's count starts over.
        NotifyKeys.clearUnseen()
        UNUserNotificationCenter.current().removeAllDeliveredNotifications()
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
        // The core's bytes go to the keychain as they are: never decoded into Strings here.
        guard live, var keys = try? await core.raw("push_notify_keys") else { return }
        NotifyKeys.save(keys)
        keys.resetBytes(in: 0..<keys.count)
        // Who may sign previews for each cap (#16); not secret, stored as is.
        if let rosters = try? await core.raw("push_rosters") { NotifyKeys.saveRosters(rosters) }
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
        // old ‖ 0 ‖ new, one buffer wiped after the call.
        var secret = Core.passcodeBytes(old) + [0] + Core.passcodeBytes(new)
        info = try await core.callSecret("change_passcode", secret: &secret)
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
        networks = Self.inOrder(nets ?? [])
        buffers = Dictionary((bufs ?? []).map { ($0.id.id, $0) }, uniquingKeysWith: { _, x in x })
        offline = [:]
        for s in conn ?? [] where !s.online {
            offline[s.url] = (s.queued, Date(timeIntervalSince1970: Double(s.sinceMs) / 1000))
        }
        pendingJoins = joins ?? []
        myAvatar = try? await core.call("my_avatar", as: String?.self)
        for n in Array(memberAvatars.keys) { Task { await loadMembers(n) } }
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

    /// Networks in my order.
    private static func inOrder(_ nets: [NetworkDTO]) -> [NetworkDTO] {
        nets.sorted { ($0.sort, $0.name.lowercased(), $0.id) < ($1.sort, $1.name.lowercased(), $1.id) }
    }

    /// Channels of a network in my sidebar order (SPEC §8.10: sections come out contiguous);
    /// queries by last activity.
    func channels(of net: String) -> [BufferDTO] {
        buffers.values.filter { $0.id.isChannel && $0.id.network == net && !$0.closed }
            .sorted { ($0.sort, $0.title.lowercased()) < ($1.sort, $1.title.lowercased()) }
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

    /// Bots at work in a buffer, sorted by nick.
    private func activityIn(_ b: BufferRef) -> [ActivityDTO] {
        (activity[b.id] ?? [:]).values.sorted { ($0.nick, $0.member) < ($1.nick, $1.member) }
    }

    /// Where a message list showing `shown` (oldest first) puts its bots at work: `inline`
    /// under the newest shown message of the thread being answered, the root or a reply in it
    /// (by its id, lowercased); `bottom` at the end of the list, the ones answering no message
    /// first, then one per thread none of whose messages is shown, marked so (`thread` is that root).
    func activityPlacement(_ b: BufferRef, shown: [ChatLine]) -> (inline: [String: String], bottom: [(text: String, thread: String?)]) {
        var parent: [String: String] = [:]
        for l in lines[b.id] ?? [] { if let id = l.id?.lowercased(), let p = l.replyTo { parent[id] = p.lowercased() } }
        var anchor: [String: String] = [:]
        for l in shown {
            guard let id = l.id?.lowercased() else { continue }
            var root = id
            for _ in 0..<64 { guard let p = parent[root] else { break }; root = p }
            anchor[root] = id
        }
        var inline: [String: [String]] = [:]
        var loose: [String] = []
        var missing: [(root: String, labels: [String])] = []
        for a in activityIn(b) {
            guard let root = a.thread?.lowercased() else { loose.append(a.label); continue }
            if let at = anchor[root] {
                inline[at, default: []].append(a.label)
            } else if let i = missing.firstIndex(where: { $0.root == root }) {
                missing[i].labels.append(a.label)
            } else {
                missing.append((root, [a.label]))
            }
        }
        var bottom: [(text: String, thread: String?)] = []
        if !loose.isEmpty { bottom.append((loose.joined(separator: " · "), nil)) }
        for m in missing { bottom.append((m.labels.joined(separator: " · ") + " (in a thread)", m.root)) }
        return (inline.mapValues { $0.joined(separator: " · ") }, bottom)
    }

    /// What the bottom of thread `root` shows: the bots working in it.
    func threadActivity(_ b: BufferRef, root: String) -> [String] {
        activityIn(b).filter { $0.thread?.lowercased() == root.lowercased() }.map(\.label)
    }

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
            activity[b.id] = nil
            if visibleBuffer == b { visibleBuffer = nil }
        case .bufferRenamed(let from, let to):
            buffers[from.id] = nil
            buffers[to.id.id] = to
            activity[from.id] = nil
        case .topic(let b, let topic, _):
            buffers[b.id]?.topic = topic
        case .membersChanged(let b):
            membersVersion[b.id, default: 0] &+= 1
            if let n = b.network {
                membersVersion["net:\(n)", default: 0] &+= 1
                // An avatar change says this for every buffer of the network: one reload covers them.
                if memberAvatars[n] != nil { Task { await loadMembers(n) } }
            }
        case .networkJoined(let n), .networkUpdated(let n):
            if let i = networks.firstIndex(where: { $0.id == n.id }) { networks[i] = n } else { networks.append(n) }
            networks = Self.inOrder(networks)
            if case .networkJoined = ev { Task { await refreshPendingJoins() } }
        case .networkLeft(let id):
            networks.removeAll { $0.id == id }
            for (k, b) in buffers where b.id.network == id { buffers[k] = nil; lines[k] = nil; activity[k] = nil }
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
        case .activity(let a):
            if a.text == nil {
                activity[a.buffer.id]?[a.member] = nil
                if activity[a.buffer.id]?.isEmpty == true { activity[a.buffer.id] = nil }
            } else {
                activity[a.buffer.id, default: [:]][a.member] = a
            }
        case .comparedKeyChanged(_, let nick):
            toast = "\(nick)'s key changed since you compared fingerprints. Compare again before trusting it."
        case .inviteAdmitted(_, let nick, _, let fingerprint, _):
            // Both fingerprints are also a notice in the network buffer; the member's page
            // (People, in the network's details) has the compare button.
            toast = "\(nick) joined on your invite. Compare fingerprints with them out loud (theirs: \(fingerprint)), then mark it under People."
        case .pushKeysChanged:
            Task { await syncNotifyKeys() }
        case .historyTransfer(let t):
            if let i = historyTransfers.firstIndex(where: { $0.id == t.id }) { historyTransfers[i] = t } else { historyTransfers.append(t) }
            syncIdleTimer()
        case .deviceLinkRequest(let r):
            Task { await refreshDeviceLinkRequests() }
            toast = "\(r.name) asks to be added as you. If it's yours, type the code it shows in Add another device."
        case .deviceLinkCode(let code):
            Task { await refreshPendingJoins() }
            toast = "Type \(code.prefix(3)) \(code.dropFirst(3)) on your other device to add this one."
        case .recoverySuggested:
            recoverySuggested = true
        case .resync:
            activity = [:]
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

    // ----- my sidebar layout (SPEC §8.10): private, synced to my own devices -----

    /// A row of a network's channel list: a named section's header, or a channel.
    enum SidebarItem: Identifiable {
        case section(network: String, name: String)
        case channel(BufferDTO)

        var id: String {
            switch self {
            case .section(let n, let name): return "section:\(n):\(name)"
            case .channel(let b): return b.id.id
            }
        }
    }

    /// The section a channel shows under; "" for the unnamed one at the top.
    static func section(of b: BufferDTO) -> String { b.section ?? "" }

    /// A network's channels with a header before each named section. The unnamed section
    /// comes first and has none.
    func sidebarItems(of net: String) -> [SidebarItem] {
        var items: [SidebarItem] = []
        var current = ""
        for b in channels(of: net) {
            let s = Self.section(of: b)
            if s != current, !s.isEmpty { items.append(.section(network: net, name: s)) }
            current = s
            items.append(.channel(b))
        }
        return items
    }

    /// A network's named sections, in order.
    func sections(of net: String) -> [String] {
        sidebarItems(of: net).compactMap { if case .section(_, let name) = $0 { return name } else { return nil } }
    }

    /// A row of `items` dragged from `from` to `to` (List `.onMove`). A channel goes to the
    /// section whose header is above where it lands, before the channel below it; a header
    /// goes before the next header, taking its channels along.
    func arrange(_ net: String, items: [SidebarItem], from: IndexSet, to: Int) async {
        var moved = items
        moved.move(fromOffsets: from, toOffset: to)
        guard let src = from.first, let i = moved.firstIndex(where: { $0.id == items[src].id }) else { return }
        switch moved[i] {
        case .channel(let b):
            var section = ""
            for item in moved[..<i].reversed() { if case .section(_, let name) = item { section = name; break } }
            var before: BufferRef?
            if i + 1 < moved.count, case .channel(let next) = moved[i + 1] { before = next.id }
            // Shown where it was dropped straight away; the core's updates follow.
            var sort = 0
            var current = ""
            for item in moved {
                switch item {
                case .section(_, let name): current = name
                case .channel(let c):
                    buffers[c.id.id]?.section = current.isEmpty ? nil : current
                    buffers[c.id.id]?.sort = sort
                    sort += 1
                }
            }
            await layout("move_channel", ["channel": b.id.json, "section": .s(section), "before": before.map(\.json) ?? .null])
        case .section(_, let name):
            let next = moved[(i + 1)...].first { if case .section = $0 { return true } else { return false } }
            var before: String?
            if case .section(_, let n)? = next { before = n }
            await layout("move_section", ["network": .s(net), "name": .s(name), "before": .opt(before)])
        }
    }

    /// `/section`, "Move to section": "" for the unnamed section; a new name starts a section.
    func moveChannel(_ b: BufferRef, to section: String) async {
        await layout("move_channel", ["channel": b.json, "section": .s(section), "before": .null])
    }

    func stepChannel(_ b: BufferRef, up: Bool) async {
        await layout("step_channel", ["channel": b.json, "up": .b(up)])
    }

    func stepSection(_ net: String, name: String, up: Bool) async {
        await layout("step_section", ["network": .s(net), "name": .s(name), "up": .b(up)])
    }

    /// Renaming to a section that exists (or to "") merges the two.
    func renameSection(_ net: String, from: String, to: String) async {
        await layout("rename_section", ["network": .s(net), "from": .s(from), "to": .s(to)])
    }

    /// Back to the shared groups in this network, on all my devices.
    func resetLayout(_ net: String) async {
        await layout("reset_layout", ["network": .s(net)])
    }

    /// A network dragged from `from` to `to`: it goes before the one below where it lands.
    func arrangeNetworks(from: IndexSet, to: Int) async {
        var moved = networks
        moved.move(fromOffsets: from, toOffset: to)
        guard let src = from.first, let i = moved.firstIndex(where: { $0.id == networks[src].id }) else { return }
        let id = moved[i].id
        let before = i + 1 < moved.count ? moved[i + 1].id : nil
        for k in moved.indices { moved[k].sort = k }
        networks = moved
        await layout("move_network", ["network": .s(id), "before": .opt(before)])
    }

    func stepNetwork(_ net: String, up: Bool) async {
        await layout("step_network", ["network": .s(net), "up": .b(up)])
    }

    /// The core re-reports every buffer and network whose place changed. A failure says so
    /// and puts back the core's order over anything shown ahead of it.
    private func layout(_ method: String, _ args: [String: J]) async {
        do {
            try await core.run(method, args)
        } catch {
            toast = error.localizedDescription
            await reloadAll()
        }
    }

    // ----- avatars (SPEC §8.14) -----

    private var memberLoads: Set<String> = []
    private var memberReloads: Set<String> = []

    /// The picture ID of `member` on `network`; nil for the default (or someone who left).
    func avatar(network: String?, member: String?) -> String? {
        guard let network, let member else { return nil }
        return memberAvatars[network]?[member]
    }

    /// Load a network's members' pictures once; `members_changed` keeps them current.
    func ensureMembers(_ net: String) async {
        if memberAvatars[net] == nil { await loadMembers(net) }
    }

    /// Re-read a network's members. A burst of `members_changed` (one per buffer) while a
    /// load runs ends in one more load, not one per event.
    func loadMembers(_ net: String) async {
        if memberLoads.contains(net) { memberReloads.insert(net); return }
        memberLoads.insert(net)
        defer { memberLoads.remove(net) }
        repeat {
            memberReloads.remove(net)
            let gen = lockGen
            guard let ms: [MemberDTO] = try? await core.call("names", ["buffer": BufferRef.network(network: net).json]),
                  live, gen == lockGen else { return }
            memberAvatars[net] = Dictionary(ms.compactMap { m in m.avatar.map { (m.id, $0) } }, uniquingKeysWith: { a, _ in a })
            if let me = ms.first(where: \.isMe) { myAvatar = me.avatar }
        } while memberReloads.contains(net)
    }

    func refreshMyAvatar() async {
        let gen = lockGen
        do {
            let a = try await core.call("my_avatar", as: String?.self)
            if live, gen == lockGen { myAvatar = a }
        } catch {}
    }

    /// Set my picture on every network from a picked photo's bytes (any format UIImage reads,
    /// HEIC included).
    func setAvatar(photo data: Data) async throws {
        guard let body = await Task.detached(priority: .userInitiated, operation: { AvatarPicture.prepare(data) }).value else {
            throw CoreError(kind: "invalid", message: "That picture couldn't be read.")
        }
        _ = try await core.raw("set_avatar", [:], body: body)
        await refreshMyAvatar()
    }

    func clearAvatar() async throws {
        try await core.run("clear_avatar")
        await refreshMyAvatar()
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
