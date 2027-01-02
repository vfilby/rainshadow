// App state rendered from core queries plus events (GUI.md §2.4: re-query on structural
// events, apply line events incrementally). Main thread only; the twin of the iOS AppModel.
package com.eff3.rainshadow.core

import android.graphics.Bitmap
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.fragment.app.FragmentActivity
import com.eff3.rainshadow.BuildConfig
import com.eff3.rainshadow.push.NotifyStore
import com.eff3.rainshadow.push.Notifier
import com.eff3.rainshadow.push.PushConfig
import com.eff3.rainshadow.push.Registration
import org.unifiedpush.android.connector.UnifiedPush
import android.graphics.BitmapFactory
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

object AppModel {
    private val scope = MainScope()
    private val main = Handler(Looper.getMainLooper())

    // ----- lifecycle -----
    var info by mutableStateOf<AppInfo?>(null)
        private set
    private var booted = false
    /** The last lock-screen / setup error, shown inline. */
    var authError by mutableStateOf<String?>(null)
    var busy by mutableStateOf(false)
        private set

    // ----- state (empty whenever locked) -----
    var networks by mutableStateOf<List<NetworkDTO>>(emptyList())
        private set
    val buffers = mutableStateMapOf<String, BufferDTO>()
    val lines = mutableStateMapOf<String, List<ChatLine>>()
    /** Paging cursor per buffer: absent once the start of history is loaded. */
    private val older = mutableStateMapOf<String, Long>()
    val offline = mutableStateMapOf<String, Int>()
    /** The servers the networks use, with the release each runs (from `/v2/info`). */
    var servers by mutableStateOf<List<ServerDTO>>(emptyList())
        private set
    var pendingJoins by mutableStateOf<List<PendingJoinDTO>>(emptyList())
        private set
    /** History owed to / sent to my other devices from this one, this run (SPEC §8.10). */
    var historyTransfers by mutableStateOf<List<HistoryTransferDTO>>(emptyList())
        private set
    /** Still going out: the other device is waiting on this one. */
    val historyOwed: List<HistoryTransferDTO> get() = historyTransfers.filter { it.open }
    /** Bumped on `members_changed` / `directory_changed` so open screens re-query. */
    val membersVersion = mutableStateMapOf<String, Int>()
    val directoryVersion = mutableStateMapOf<String, Int>()
    /** Each open buffer's members (`names`), for the avatars on its message rows. Reloaded
     *  on `members_changed`, which also comes for every buffer of a network when someone's
     *  picture changes (SPEC §8.14). */
    val members = mutableStateMapOf<String, List<MemberDTO>>()
    /** My picture's ID (`my_avatar`), null for the default orca; one for every network. */
    var myAvatar by mutableStateOf<String?>(null)
        private set
    /** Bumped on any thread-relevant line event, so an open thread re-queries. */
    var threadVersion by mutableIntStateOf(0)
        private set
    /** Bots' activity lines, the latest per (buffer, member), keyed "<buffer key> <member>".
     *  Memory only; the core sends a clear when one lapses, so no timers here. */
    val activities = mutableStateMapOf<String, ActivityDTO>()

    private fun activitiesIn(buffer: BufferRef): List<ActivityDTO> =
        activities.values.filter { it.buffer.key == buffer.key }.sortedBy { it.nick }

    /** Where a message list showing [shown] (oldest first) puts its bots at work. */
    class ActivityPlacement(
        /** Under the newest shown message of the thread being answered, the root or a reply in
         *  it, by its id (lowercased). */
        val inline: Map<String, String>,
        /** At the end of the list: the ones answering no message first, then one per thread
         *  none of whose messages is shown, marked so ([thread] is that root). */
        val bottom: List<Pair<String, String?>>,
    )

    fun activityPlacement(buffer: BufferRef, shown: List<ChatLine>): ActivityPlacement {
        val parent = HashMap<String, String>()
        for (l in lines[buffer.key].orEmpty()) {
            val id = l.id ?: continue
            parent[id.lowercase()] = l.replyTo?.lowercase() ?: continue
        }
        val anchor = HashMap<String, String>()
        for (l in shown) {
            val id = l.id?.lowercase() ?: continue
            var root = id
            for (i in 0 until 64) root = parent[root] ?: break
            anchor[root] = id
        }
        val inline = linkedMapOf<String, MutableList<String>>()
        val loose = mutableListOf<String>()
        val missing = linkedMapOf<String, MutableList<String>>()
        for (a in activitiesIn(buffer)) {
            val root = a.thread?.lowercase()
            when {
                root == null -> loose += a.label
                root in anchor -> inline.getOrPut(anchor.getValue(root)) { mutableListOf() } += a.label
                else -> missing.getOrPut(root) { mutableListOf() } += a.label
            }
        }
        val bottom = buildList<Pair<String, String?>> {
            if (loose.isNotEmpty()) add(loose.joinToString(" · ") to null)
            for ((root, labels) in missing) add("${labels.joinToString(" · ")} (in a thread)" to root)
        }
        return ActivityPlacement(inline.mapValues { it.value.joinToString(" · ") }, bottom)
    }

    /** What the bottom of thread [root] shows: the bots working in it. */
    fun threadActivity(buffer: BufferRef, root: String): List<String> =
        activitiesIn(buffer).filter { it.thread.equals(root, ignoreCase = true) }.map { it.label }

    private fun dropActivities(bufferKey: String) {
        activities.keys.filter { it.startsWith("$bufferKey ") }.forEach { activities.remove(it) }
    }

    /** A transient notice ("You were removed from #x", background errors). */
    var toast by mutableStateOf<String?>(null)
    /** The buffer on screen, so its lines are marked read as they arrive. */
    var visibleBuffer by mutableStateOf<BufferRef?>(null)
    /** A newer release on GitHub (sideloaded: nothing else says so). */
    var update by mutableStateOf<UpdateCheck?>(null)
        private set
    /** The newest release the last check found, newer than this build or not. Every push
     *  releases everything under one version, so a server older than this needs updating. */
    var latestRelease by mutableStateOf<String?>(null)
        private set

    /** What a network's server runs (null until read, or when it predates reporting it). */
    fun serverVersion(url: String?): String? = servers.firstOrNull { it.url == url }?.version

    /** The release a server should move to when the newest release is newer than what it
     *  runs; null when it's current or either version is unknown. */
    fun serverUpdate(url: String?): String? {
        val v = serverVersion(url) ?: return null
        val latest = latestRelease ?: return null
        return if (Fmt.isNewer(latest, v)) latest else null
    }

    /** Screens stacked over the home screen (the iOS app's sheets). */
    val sheets = mutableStateListOf<Sheet>()

    // ----- settings (not secrets: plain preferences, known while locked) -----
    var devMode by mutableStateOf(Platform.prefs.getBoolean("devMode", false))
        private set
    var pollMs by mutableIntStateOf(Platform.prefs.getInt("pollMs", 2000))
        private set
    /** FLAG_SECURE: no screenshots, screen recording or app-switcher thumbnails. Off by
     *  default: it stops people sharing a screenshot of an error, and anyone with another
     *  camera gets around it anyway. */
    var blockScreenshots by mutableStateOf(Platform.prefs.getBoolean("blockScreenshots", false))
        private set
    var checkUpdates by mutableStateOf(Platform.prefs.getBoolean("checkUpdates", true))
        private set

    fun changeDevMode(on: Boolean) { devMode = on; Platform.prefs.edit().putBoolean("devMode", on).apply() }
    fun changeBlockScreenshots(on: Boolean) { blockScreenshots = on; Platform.prefs.edit().putBoolean("blockScreenshots", on).apply() }
    fun changeCheckUpdates(on: Boolean) {
        checkUpdates = on
        Platform.prefs.edit().putBoolean("checkUpdates", on).apply()
        if (on) scope.launch { checkForUpdate(force = true) } else update = null
    }

    val phase: String? get() = info?.phase

    /** The data dir has a passcode. False: the user declined one (SPEC §9.1); the files are
     *  plaintext, `openPlain` opens them without asking, and leaving the app doesn't lock. */
    val encrypted: Boolean get() = info?.encrypted != false

    fun boot() {
        if (booted) return
        booted = true
        Platform.cleanExports()
        Core.start(Platform.dataDir().absolutePath, pollMs.toLong()) { bytes ->
            // Rust thread → main looper, FIFO, so events apply in order.
            val ev = CoreEvent.parse(bytes) ?: return@start
            main.post { apply(ev) }
        }
        scope.launch {
            syncBiometricAvailability()
            refreshInfo()
        }
        bootPush()
        // Instances stay open a long time: re-ask while unlocked, not only at unlock.
        scope.launch {
            while (true) {
                delay(UPDATE_EVERY_MS)
                if (live && phase == "running") checkForUpdate()
            }
        }
    }

    suspend fun refreshInfo() {
        info = runCatching { Core.call<AppInfo>("app_info") }.getOrNull()
    }

    /** Tell the core whether this device can do strong biometric unlock right now. */
    suspend fun syncBiometricAvailability() {
        val reason = Biometric.unavailableReason()
        runCatching { info = Core.call("set_biometric_availability", args("available" to (reason == null), "reason" to reason)) }
    }

    // ----- setup, unlock, lock -----

    fun setup(passcode: String) = auth { info = Core.callSecret("setup", Core.passcodeBytes(passcode)) }

    fun unlock(passcode: String) = auth(typedPasscode = true) { info = Core.callSecret("unlock", Core.passcodeBytes(passcode)) }

    /** No passcode: a fresh dir is made with plaintext files (setup's "Continue without a
     *  passcode"), and such a dir is opened again after a lock or in a fresh process. */
    fun openPlain() = auth { info = Core.call("open_plain") }

    /** Offer biometric unlock: the vault has the wrapping, this device has the sealed key. */
    val biometricReady: Boolean get() = info?.biometricUnlock == true && Biometric.hasSealedKey()
    val biometricOffered: Boolean get() = info?.biometricAvailable == true

    fun unlockBiometric(activity: FragmentActivity) {
        if (!biometricReady) return
        auth(quietCancel = true) { info = Biometric.unlock(activity) }
    }

    /**
     * Typing the passcode every time is the main reason the app feels like a hassle, so
     * biometric unlock is offered once more after a passcode unlock (or after a passcode is
     * set) when the device can do it and it isn't on: a dialog over the home screen. Asked
     * once; either answer is remembered, and Settings keeps the switch.
     */
    var biometricOffer by mutableStateOf(false)
        private set

    private val biometricAsked: Boolean get() = Platform.prefs.getBoolean("biometricAsked", false)

    fun markBiometricAsked() {
        biometricOffer = false
        Platform.prefs.edit().putBoolean("biometricAsked", true).apply()
    }

    private fun offerBiometricOnce() {
        if (biometricOffered && !biometricReady && !biometricAsked) biometricOffer = true
    }

    private fun auth(quietCancel: Boolean = false, typedPasscode: Boolean = false, f: suspend () -> Unit): Job = scope.launch {
        busy = true
        authError = null
        val gen = lockGen
        try {
            f()
            // Locked while this was running: whatever it returned is stale.
            if (gen != lockGen) {
                refreshInfo()
                return@launch
            }
            if (phase == "running") {
                live = true
                // Biometrics changed and the sealed key was dropped: drop the core's wrapping too.
                if (info?.biometricUnlock == true && !Biometric.hasSealedKey()) {
                    runCatching { info = Core.call("set_biometric", args("enabled" to false)) }
                }
                if (typedPasscode) offerBiometricOnce()
                reloadAll()
                syncPush()
                checkForUpdate()
            }
        } catch (e: CoreError) {
            if (gen != lockGen) return@launch
            if (!(quietCancel && e.kind == "cancelled")) {
                authError = if (e.kind == "wrong_passcode") "That passcode isn't right." else e.message
            }
        } catch (e: Exception) {
            authError = e.message ?: "Something went wrong."
        } finally {
            busy = false
        }
    }

    /** Core events and reloads are applied only between an unlock and the next lock. */
    private var live = false
    /** Bumped by every lock: results of calls that started before it are dropped. */
    var lockGen = 0
        private set

    /** Stop the core (dropping the data key) and forget everything decrypted. */
    fun lock(): Job {
        live = false
        lockGen++
        wipeMemory()
        return scope.launch {
            try {
                info = Core.call("lock")
            } catch (e: Exception) {
                Log.w("rainshadow", "lock failed: $e")
            }
            // Anything a reload in flight brought back while the core was stopping.
            wipeMemory()
        }
    }

    private fun wipeMemory() {
        networks = emptyList()
        servers = emptyList()
        historyTransfers = emptyList()
        buffers.clear()
        lines.clear()
        older.clear()
        offline.clear()
        activities.clear()
        members.clear()
        myAvatar = null
        AvatarCache.clear()
        pendingJoins = emptyList()
        toast = null
        visibleBuffer = null
        sheets.clear()
        ImageCache.clear()
        Platform.cleanExports()
    }

    suspend fun eraseAll(passcode: String) {
        val i: AppInfo = Core.callSecret("erase_all", Core.passcodeBytes(passcode))
        live = false
        lockGen++
        wipeMemory()
        Biometric.forget()
        forgetPush()
        info = i
    }

    suspend fun changePasscode(old: String, new: String) {
        // old ‖ 0 ‖ new, one buffer wiped after the call.
        val o = Core.passcodeBytes(old)
        val n = Core.passcodeBytes(new)
        val body = ByteArray(o.size + 1 + n.size)
        o.copyInto(body)
        n.copyInto(body, o.size + 1)
        o.fill(0)
        n.fill(0)
        info = Core.callSecret("change_passcode", body)
    }

    /** Encrypt a data dir that has no passcode (Settings → "Set a passcode"). */
    suspend fun addPasscode(passcode: String) {
        info = Core.callSecret("add_passcode", Core.passcodeBytes(passcode))
        offerBiometricOnce()
    }

    /** Back to plaintext files (Settings → "Remove passcode"); the sealed biometric key goes too. */
    suspend fun removePasscode(passcode: String) {
        info = Core.callSecret("remove_passcode", Core.passcodeBytes(passcode))
        Biometric.forget()
    }

    suspend fun setBiometric(on: Boolean, activity: FragmentActivity) {
        info = if (on) Biometric.enable(activity) else Biometric.disable()
    }

    fun changePollMs(ms: Int) {
        pollMs = ms
        Platform.prefs.edit().putInt("pollMs", ms).apply()
        scope.launch { runCatching { Core.raw("set_poll_ms", args("ms" to ms)) } }
    }

    // ----- leaving the foreground -----

    /**
     * Leaving the foreground locks: the core stops and drops the data key, and every
     * decrypted line is dropped from memory. Opening a system screen on purpose (photo or
     * file picker, share sheet, the camera permission) is an *excursion*: the lock waits up
     * to two minutes for the user to come back, then happens anyway.
     */
    private var excursionUntil = 0L
    private var pendingLock: Job? = null

    fun beginExcursion() {
        excursionUntil = SystemClock.elapsedRealtime() + 5_000
    }

    fun onBackground() {
        // Without a passcode there's no key to drop: the app stays open, like any other.
        if (phase == null || !encrypted) return
        pendingLock?.cancel()
        // Always, not only when running: an unlock may be in flight (Argon2id takes a
        // moment), and the core refuses to start after a lock it didn't see coming.
        if (SystemClock.elapsedRealtime() < excursionUntil && phase == "running") {
            pendingLock = scope.launch {
                delay(120_000)
                lock()
            }
        } else {
            lock()
        }
        excursionUntil = 0
    }

    fun onForeground() {
        pendingLock?.cancel()
        pendingLock = null
        if (booted) scope.launch {
            syncBiometricAvailability()
            if (info == null) refreshInfo()
            if (live && phase == "running") checkForUpdate()
        }
    }

    // ----- notifications (SPEC §8.9) -----

    /** This build has a push relay. Otherwise Settings says "Not in this build". */
    val pushAvailable: Boolean get() = PushConfig.current != null
    /** The user turned notifications on (Settings). Plain preference, known while locked. */
    var pushWanted by mutableStateOf(Platform.prefs.getBoolean("pushWanted", false))
        private set
    /** `activity` | `where` | `full`: what the lock screen may show. */
    var pushTier by mutableStateOf(Platform.prefs.getString("pushTier", null) ?: "activity")
        private set
    /** `direct` | `all`: which messages wake this phone. */
    var pushLevel by mutableStateOf(Platform.prefs.getString("pushLevel", null) ?: "direct")
        private set
    /** The core has settings with an endpoint: caps are (being) published. */
    var pushOn by mutableStateOf(false)
        private set
    /** The UnifiedPush registration, when the distributor has handed one over. */
    var pushRegistered by mutableStateOf(NotifyStore.registration() != null)
        private set
    /** What's wrong, if anything (no distributor, a refusal), for Settings. */
    var pushProblem by mutableStateOf<String?>(null)
        private set
    /** The distributor app in use, for Settings ("Delivered by ntfy"). */
    var pushDistributor by mutableStateOf<String?>(null)
        private set

    /** UnifiedPush distributors installed on this phone (package names). */
    fun pushDistributors(): List<String> = runCatching { UnifiedPush.getDistributors(Platform.app) }.getOrDefault(emptyList())

    /** A distributor's app name for display. */
    fun appName(pkg: String): String = runCatching {
        val pm = Platform.app.packageManager
        pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString()
    }.getOrDefault(pkg)

    private fun refreshDistributor() {
        pushDistributor = runCatching { UnifiedPush.getAckDistributor(Platform.app) ?: UnifiedPush.getSavedDistributor(Platform.app) }.getOrNull()
    }

    /**
     * At start, locked or not: tell the core which relay this build trusts (so wakes to
     * caps naming it go out: this phone wakes others whatever its own settings), and if
     * notifications are wanted but the distributor hasn't answered yet, ask it again.
     */
    private fun bootPush() {
        val cfg = PushConfig.current ?: return
        Notifier.ensureChannel()
        scope.launch { runCatching { Core.run("set_push_relays", args("relays" to listOf(cfg.relayUrl))) } }
        refreshDistributor()
        if (pushWanted && NotifyStore.registration() == null && pushDistributor != null) {
            registerPush()
        }
    }

    /** Ask the saved distributor for an endpoint (its answer comes through PushServiceImpl). */
    private fun registerPush() {
        val cfg = PushConfig.current ?: return
        pushProblem = null
        runCatching { UnifiedPush.register(Platform.app, vapid = cfg.vapidKey) }
            .onFailure { pushProblem = "Couldn't ask your UnifiedPush app to register: ${it.message}" }
    }

    /**
     * Turn notifications on or off. On needs a distributor: the saved one, the only one
     * installed, or the one the user picks in the dialog UnifiedPush shows (hence the
     * activity). The Android 13+ permission is the caller's job (Settings asks first).
     */
    fun setPushWanted(on: Boolean, activity: FragmentActivity) {
        if (PushConfig.current == null) return
        pushWanted = on
        Platform.prefs.edit().putBoolean("pushWanted", on).apply()
        pushProblem = null
        if (!on) {
            runCatching { UnifiedPush.unregister(Platform.app) }
            forgetPush()
            scope.launch { syncPush() }
            return
        }
        UnifiedPush.tryUseCurrentOrDefaultDistributor(activity) { ok ->
            main.post {
                refreshDistributor()
                if (ok) registerPush()
                else pushProblem = "No UnifiedPush app is installed. Install one, such as ntfy, then turn notifications on again."
            }
        }
    }

    /** Settings → "Delivered by": choose another distributor. Re-registers with it. */
    fun pickPushDistributor(activity: FragmentActivity) {
        UnifiedPush.tryPickDistributor(activity) { ok ->
            main.post {
                refreshDistributor()
                if (ok) {
                    NotifyStore.saveRegistration(null)
                    pushRegistered = false
                    registerPush()
                }
            }
        }
    }

    fun changePushTier(tier: String) {
        pushTier = tier
        Platform.prefs.edit().putString("pushTier", tier).apply()
        scope.launch { syncPush() }
    }

    fun changePushLevel(level: String) {
        pushLevel = level
        Platform.prefs.edit().putString("pushLevel", level).apply()
        scope.launch { syncPush() }
    }

    /** PushServiceImpl: the distributor handed over (or changed) our endpoint. */
    fun onPushRegistration() {
        pushRegistered = true
        pushProblem = null
        refreshDistributor()
        scope.launch { syncPush() }
    }

    fun onPushRegistrationFailed(text: String) {
        pushProblem = text
    }

    /** PushServiceImpl: the distributor dropped us (uninstalled, logged out). */
    fun onPushUnregistered() {
        pushRegistered = false
        if (pushWanted) pushProblem = "Your UnifiedPush app dropped rainshadow's registration. Turn notifications off and on to register again."
        scope.launch { syncPush() }
    }

    private fun forgetPush() {
        NotifyStore.clear()
        Notifier.clearAll()
        pushRegistered = false
        pushOn = false
    }

    /**
     * Bring the core in line with the settings (after every unlock and on each change):
     * settings with the endpoint when wanted and registered, none otherwise; then copy the
     * notify keys and rosters for the push handler, and clear what the lock screen shows.
     */
    suspend fun syncPush() {
        val cfg = PushConfig.current ?: return
        if (!live || phase != "running") return
        val reg = NotifyStore.registration()
        pushRegistered = reg != null
        val settings: Any? = if (pushWanted && reg != null) mapOf(
            "relayUrl" to cfg.relayUrl,
            "relayKeyId" to cfg.relayKeyId,
            "relayPublicKey" to cfg.relayPublicKey,
            "webPush" to mapOf("endpoint" to reg.endpoint, "p256dh" to reg.p256dh, "auth" to reg.auth),
            "tier" to pushTier,
            "level" to pushLevel,
        ) else null
        try {
            Core.run("set_push", args("settings" to settings))
            val s: PushSettingsDTO = Core.call("push_settings")
            pushOn = s.enabled
        } catch (e: CoreError) {
            Log.w("rainshadow", "set_push: ${e.message}")
            if (e.kind != "locked") pushProblem = e.message
        } catch (e: Exception) {
            Log.w("rainshadow", "set_push: $e")
        }
        syncNotifyKeys()
        NotifyStore.resetUnseen()
        Notifier.clearAll()
    }

    /** The core's notify keys and rosters, stored as they are for the push handler. */
    suspend fun syncNotifyKeys() {
        if (!live || phase != "running") return
        runCatching {
            val keys = Core.raw("push_notify_keys")
            try { NotifyStore.saveKeys(keys) } finally { keys.fill(0) }
            NotifyStore.saveRosters(Core.raw("push_rosters"))
        }.onFailure { Log.w("rainshadow", "notify keys: $it") }
    }

    // ----- updates -----

    private const val UPDATE_EVERY_MS = 6 * 3600_000L
    private var lastUpdateCheck = 0L

    /** Ask GitHub (through the core) at most every 6 hours (after unlock, on return to the
     *  foreground, and on a timer while unlocked); release builds only. */
    suspend fun checkForUpdate(force: Boolean = false) {
        if (!checkUpdates || (BuildConfig.DEBUG && !force)) return
        val now = SystemClock.elapsedRealtime()
        if (!force && lastUpdateCheck != 0L && now - lastUpdateCheck < UPDATE_EVERY_MS) return
        lastUpdateCheck = now
        val r = runCatching { Core.call<UpdateCheck>("check_update") }.getOrNull() ?: return
        r.latest?.let { latestRelease = it }
        update = r.takeIf { it.newer }
    }

    // ----- loading -----

    suspend fun reloadAll() {
        if (!live || phase != "running") return
        val gen = lockGen
        val n = scope.async { runCatching { Core.call<List<NetworkDTO>>("networks") }.getOrNull() }
        val b = scope.async { runCatching { Core.call<List<BufferDTO>>("buffers") }.getOrNull() }
        val c = scope.async { runCatching { Core.call<List<ConnectivityDTO>>("connectivity") }.getOrNull() }
        val p = scope.async { runCatching { Core.call<List<PendingJoinDTO>>("pending_joins") }.getOrNull() }
        val h = scope.async { runCatching { Core.call<List<HistoryTransferDTO>>("history_transfers") }.getOrNull() }
        val s = scope.async { runCatching { Core.call<List<ServerDTO>>("servers") }.getOrNull() }
        val (nets, bufs, conn, joins) = listOf(n.await(), b.await(), c.await(), p.await())
        val hist = h.await()
        val srv = s.await()
        if (!live || gen != lockGen) return
        servers = srv.orEmpty()
        @Suppress("UNCHECKED_CAST")
        networks = sortNetworks((nets as List<NetworkDTO>?).orEmpty())
        historyTransfers = hist.orEmpty()
        buffers.clear()
        @Suppress("UNCHECKED_CAST")
        (bufs as List<BufferDTO>?).orEmpty().forEach { buffers[it.id.key] = it }
        offline.clear()
        @Suppress("UNCHECKED_CAST")
        (conn as List<ConnectivityDTO>?).orEmpty().filter { !it.online }.forEach { offline[it.url] = it.queued }
        @Suppress("UNCHECKED_CAST")
        pendingJoins = (joins as List<PendingJoinDTO>?).orEmpty()
        // Loaded buffers: reload their newest page.
        for (key in lines.keys.toList()) {
            val ref = buffers[key]?.id
            if (ref != null) loadNewest(ref) else lines.remove(key)
        }
    }

    suspend fun refreshPendingJoins() {
        pendingJoins = runCatching { Core.call<List<PendingJoinDTO>>("pending_joins") }.getOrDefault(pendingJoins)
    }

    suspend fun loadNewest(b: BufferRef) {
        val gen = lockGen
        val page = runCatching { Core.call<HistoryPage>("history_before", args("buffer" to b, "limit" to 100)) }.getOrNull() ?: return
        if (!live || gen != lockGen) return
        lines[b.key] = page.lines
        if (page.before != null) older[b.key] = page.before else older.remove(b.key)
    }

    suspend fun loadIfNeeded(b: BufferRef) {
        if (lines[b.key] == null) loadNewest(b)
    }

    /** Load [b]'s members once; [apply] keeps them current. */
    suspend fun loadMembersIfNeeded(b: BufferRef) {
        if (members[b.key] == null) loadMembers(b)
    }

    suspend fun loadMembers(b: BufferRef) {
        val gen = lockGen
        val m = runCatching { Core.call<List<MemberDTO>>("names", args("buffer" to b)) }.getOrNull() ?: return
        if (!live || gen != lockGen) return
        members[b.key] = m
    }

    /** The sender of [l] in its buffer's member list; null when not there (they left). */
    fun sender(l: ChatLine): MemberDTO? {
        val from = l.from ?: return null
        return members[l.buffer.key]?.firstOrNull { it.id == from }
    }

    suspend fun loadMyAvatar() {
        val gen = lockGen
        val a = runCatching { Core.call<String?>("my_avatar") }.getOrElse { return }
        if (live && gen == lockGen) myAvatar = a
    }

    /** Set my picture (every network) from bytes the core reads: PNG, JPEG, GIF or WebP. */
    suspend fun setAvatar(image: ByteArray) {
        Core.raw("set_avatar", body = image)
        loadMyAvatar()
    }

    suspend fun clearAvatar() {
        Core.run("clear_avatar")
        loadMyAvatar()
    }

    suspend fun loadOlder(b: BufferRef) {
        val cursor = older[b.key] ?: return
        val gen = lockGen
        val page = runCatching {
            Core.call<HistoryPage>("history_before", args("buffer" to b, "before" to cursor, "limit" to 100))
        }.getOrNull() ?: return
        if (!live || gen != lockGen) return
        val have = lines[b.key].orEmpty().map { it.key }.toSet()
        lines[b.key] = page.lines.filter { it.key !in have } + lines[b.key].orEmpty()
        if (page.before != null) older[b.key] = page.before else older.remove(b.key)
    }

    fun hasOlder(b: BufferRef) = older.containsKey(b.key)

    fun markRead(b: BufferRef) {
        val buf = buffers[b.key] ?: return
        if (buf.unread == 0 && buf.mentions == 0 && buf.forYou == 0) return
        scope.launch { runCatching { Core.run("mark_read", args("buffer" to b)) } }
    }

    // ----- derived -----

    fun network(id: String?): NetworkDTO? = networks.firstOrNull { it.id == id }

    /** Channels of a network in my order (sections together); queries by last activity. */
    fun channels(net: String): List<BufferDTO> = sortChannels(buffers.values
        .filter { it.id.isChannel && it.id.network == net && !it.closed })

    fun queries(net: String): List<BufferDTO> = buffers.values
        .filter { it.id.isQuery && it.id.network == net && !it.closed }
        .sortedByDescending { it.lastActivityMs }

    /**
     * The network's own buffer: what the network and its server have to say (joins, invites
     * accepted, devices, history sent, errors), and where commands go.
     */
    fun networkBuffer(net: String): BufferDTO? = buffers[BufferRef.network(net).key]

    val forYouTotal: Int get() = buffers.values.sumOf { it.forYou }

    fun line(b: BufferRef, id: String): ChatLine? = lines[b.key]?.firstOrNull { it.id == id }

    // ----- events -----

    fun apply(ev: CoreEvent) {
        if (!live || phase != "running") return
        when (ev) {
            is CoreEvent.Line -> {
                if (lines[ev.line.buffer.key] != null) upsert(ev.line, append = true)
                if (ev.line.replyTo != null) threadVersion++
                if (visibleBuffer == ev.line.buffer) markRead(ev.line.buffer)
            }
            is CoreEvent.LineUpdated -> { upsert(ev.line, append = false); threadVersion++ }
            is CoreEvent.LineRemoved -> {
                lines[ev.buffer.key]?.let { l -> lines[ev.buffer.key] = l.filter { it.id != ev.id } }
                threadVersion++
            }
            is CoreEvent.PushKeysChanged -> scope.launch { syncNotifyKeys() }
            is CoreEvent.BufferChanged -> buffers[ev.buffer.id.key] = ev.buffer
            is CoreEvent.BufferClosed -> {
                buffers.remove(ev.buffer.key)
                lines.remove(ev.buffer.key)
                members.remove(ev.buffer.key)
                dropActivities(ev.buffer.key)
                if (visibleBuffer == ev.buffer) visibleBuffer = null
            }
            is CoreEvent.BufferRenamed -> {
                buffers.remove(ev.from.key)
                dropActivities(ev.from.key)
                buffers[ev.to.id.key] = ev.to
            }
            is CoreEvent.Topic -> buffers[ev.buffer.key]?.let { buffers[ev.buffer.key] = it.copy(topic = ev.topic) }
            is CoreEvent.MembersChanged -> {
                if (members[ev.buffer.key] != null) scope.launch { loadMembers(ev.buffer) }
                membersVersion[ev.buffer.key] = (membersVersion[ev.buffer.key] ?: 0) + 1
                ev.buffer.network?.let { n -> membersVersion["net:$n"] = (membersVersion["net:$n"] ?: 0) + 1 }
            }
            is CoreEvent.NetworkChanged -> {
                val i = networks.indexOfFirst { it.id == ev.network.id }
                // A move sends one of these for every network whose place changed.
                networks = sortNetworks(if (i >= 0) networks.toMutableList().also { it[i] = ev.network } else networks + ev.network)
                if (ev.joined) scope.launch { refreshPendingJoins() }
            }
            is CoreEvent.NetworkLeft -> {
                networks = networks.filter { it.id != ev.network }
                buffers.entries.filter { it.value.id.network == ev.network }.map { it.key }.forEach { buffers.remove(it); lines.remove(it); members.remove(it); dropActivities(it) }
            }
            is CoreEvent.DirectoryChanged -> directoryVersion[ev.network] = (directoryVersion[ev.network] ?: 0) + 1
            // Into the buffer it's for when that one is loaded (the network buffer, as on the
            // desktop); the client-wide status buffer has no screen here, so a toast.
            is CoreEvent.Status -> if (!notice(ev.text, ev.buffer)) toast = ev.text
            is CoreEvent.Error -> {
                ev.buffer?.let { notice(ev.text, it) }
                toast = ev.text
            }
            is CoreEvent.Connectivity -> if (ev.online) offline.remove(ev.serverUrl) else offline[ev.serverUrl] = ev.queued
            is CoreEvent.ServerUpdated ->
                servers = if (servers.any { it.url == ev.server.url }) servers.map { if (it.url == ev.server.url) ev.server else it } else servers + ev.server
            CoreEvent.ThreadUpdated -> threadVersion++
            is CoreEvent.ComparedKeyChanged ->
                toast = "${ev.nick}'s key changed since you compared fingerprints. Compare again before trusting it."
            // Both fingerprints are also a notice in the network buffer; the member's sheet
            // (People, in the network's details) has the compare button.
            is CoreEvent.InviteAdmitted ->
                toast = "${ev.nick} joined on your invite. Compare fingerprints with them out loud (theirs: ${ev.fingerprint}), then mark it under People."
            is CoreEvent.HistoryTransfer -> {
                val t = ev.transfer
                historyTransfers = if (historyTransfers.any { it.id == t.id }) historyTransfers.map { if (it.id == t.id) t else it } else historyTransfers + t
            }
            is CoreEvent.DeviceLinkRequest -> {
                scope.launch { refreshDeviceLinkRequests() }
                toast = "${ev.request.name} asks to be added as you. If it's yours, type the code it shows in Add another device."
            }
            is CoreEvent.DeviceLinkCode -> {
                scope.launch { refreshPendingJoins() }
                toast = "Type ${ev.code.take(3)} ${ev.code.drop(3)} on your other device to add this one."
            }
            // SPEC §3.3: the home screen offers the recovery sheet once nothing else is up.
            CoreEvent.RecoverySuggested -> if (sheets.isEmpty()) present(Sheet.Recovery)
            is CoreEvent.Activity -> {
                val a = ev.activity
                val k = "${a.buffer.key} ${a.member}"
                if (a.cleared) activities.remove(k) else activities[k] = a
            }
            CoreEvent.Resync -> { activities.clear(); scope.launch { reloadAll() } }
            CoreEvent.Other -> {}
        }
    }

    /** Devices waiting on my device links for their code (SPEC §3.2). */
    var deviceLinkRequests by mutableStateOf<List<DeviceLinkRequestDTO>>(emptyList())

    suspend fun refreshDeviceLinkRequests() {
        deviceLinkRequests = runCatching { Core.call<List<DeviceLinkRequestDTO>>("device_link_requests") }.getOrDefault(deviceLinkRequests)
    }

    /** `/device confirm <code>`: let in the device that shows `code`. */
    suspend fun confirmDeviceLink(code: String) {
        Core.call<String>("confirm_device_link", args("code" to code))
        refreshDeviceLinkRequests()
    }

    /**
     * A local notice line, as the desktop's `--` lines: the core doesn't store it, so it lasts
     * until the buffer reloads. False when the buffer isn't loaded.
     */
    private fun notice(text: String, b: BufferRef): Boolean {
        val arr = lines[b.key] ?: return false
        localSeq -= 1
        lines[b.key] = arr + ChatLine(
            buffer = b, nick = "--", tsMs = System.currentTimeMillis(), kind = "notice", text = text, mine = true, seq = localSeq,
        )
        return true
    }

    /** Negative, so a local notice never shares a key with a stored line. */
    private var localSeq = 0L

    private fun upsert(l: ChatLine, append: Boolean) {
        val arr = lines[l.buffer.key]?.toMutableList() ?: return
        val i = arr.indexOfLast { it.key == l.key || (it.seq == l.seq && it.id == null) }
        when {
            i >= 0 -> arr[i] = l
            append -> arr.add(l)
            else -> return
        }
        lines[l.buffer.key] = arr
    }

    // ----- actions (thin wrappers; screens call the core directly for one-offs) -----

    fun launch(f: suspend () -> Unit): Job = scope.launch {
        try { f() } catch (e: CoreError) { toast = e.message } catch (e: Exception) { toast = e.message }
    }

    suspend fun send(b: BufferRef, text: String, replyTo: String? = null, action: Boolean = false) {
        Core.run(if (action) "send_action" else "send", args("buffer" to b, "text" to text, "replyTo" to replyTo))
    }

    /**
     * `/join #name [secret]`: a secret channel is always new; an open one is joined if it
     * exists, else created (as in the other clients).
     */
    suspend fun joinOrCreate(network: String, name: String, secret: Boolean): BufferRef {
        val n = if (name.startsWith("#")) name else "#$name"
        if (secret) return Core.call("create_channel", args("network" to network, "name" to n, "closed" to true))
        return try {
            Core.call("join_channel", args("network" to network, "name" to n))
        } catch (e: CoreError) {
            if (e.kind != "no_such_channel") throw e
            Core.call("create_channel", args("network" to network, "name" to n, "closed" to false))
        }
    }

    fun react(l: ChatLine, emoji: String) {
        val id = l.id ?: return
        val me = network(l.buffer.network)?.myNick ?: ""
        val mine = l.reactions.firstOrNull { it.emoji == emoji }?.nicks?.contains(me) ?: false
        launch { Core.run("react", args("buffer" to l.buffer, "target" to id, "emoji" to emoji, "remove" to mine)) }
    }

    // ----- sheets -----

    fun present(s: Sheet) { sheets.add(s) }
    fun dismiss() { sheets.removeLastOrNull() }
    fun dismissAll() { sheets.clear() }

    /** Select from a sheet: close every sheet and show the buffer. */
    var selection by mutableStateOf<String?>(null)
    fun select(b: BufferRef) {
        sheets.clear()
        selection = b.key
    }
}

/** Decrypted image previews, in memory only (never written to disk), dropped on lock. */
object ImageCache {
    private val images = LinkedHashMap<String, Bitmap>()
    /** Bumped by [clear]: a preview fetched before a lock isn't kept after it. */
    var generation = 0
        private set

    @Synchronized fun get(k: String): Bitmap? = images[k]

    @Synchronized fun put(k: String, b: Bitmap, gen: Int): Boolean {
        if (gen != generation) return false
        if (images.size > 60) images.clear()
        images[k] = b
        return true
    }

    @Synchronized fun clear() {
        images.clear()
        generation++
    }
}

/**
 * Members' pictures (SPEC §8.14) by picture ID, decoded, in memory only and dropped on lock.
 * The ID changes with the picture, so an entry never goes stale. Main thread only. A picture
 * that can't be read stays the default orca until the next lock (the core has it locally,
 * so trying again wouldn't help).
 */
object AvatarCache {
    private val scope = MainScope()
    private val images = android.util.LruCache<String, ImageBitmap>(128)
    private val failed = HashSet<String>()
    private val loading = HashMap<String, Deferred<ImageBitmap?>>()
    private var generation = 0

    fun get(id: String): ImageBitmap? = images.get(id)

    /** The picture, fetched and decoded once however many rows ask; null → the default. */
    suspend fun load(id: String): ImageBitmap? {
        images.get(id)?.let { return it }
        if (id in failed) return null
        val gen = generation
        val job = loading.getOrPut(id) {
            scope.async {
                val img = try {
                    val bytes = Core.raw("avatar_image", args("id" to id))
                    withContext(Dispatchers.Default) {
                        BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
                    }
                } catch (e: Exception) {
                    null
                }
                if (gen == generation) {
                    loading.remove(id)
                    if (img != null) images.put(id, img) else failed.add(id)
                }
                img
            }
        }
        val img = job.await()
        return if (gen == generation) img else null
    }

    fun clear() {
        images.evictAll()
        failed.clear()
        loading.clear()
        generation++
    }
}

/** What is stacked over the home screen. */
sealed interface Sheet {
    data class Create(val link: String = "") : Sheet
    data class Join(val link: String = "") : Sheet
    data object Settings : Sheet
    data class Network(val network: String) : Sheet
    data class Invite(val network: String) : Sheet
    data class DeviceLink(val network: String) : Sheet
    data class NewChannel(val network: String) : Sheet
    data class NewQuery(val network: String) : Sheet
    data class Directory(val network: String) : Sheet
    data object ForYou : Sheet
    data class Member(val network: String, val nick: String) : Sheet
    data class BufferInfo(val buffer: BufferRef) : Sheet
    data class Thread(val buffer: BufferRef, val root: ChatLine) : Sheet
    data class Path(val line: ChatLine) : Sheet
    data class React(val line: ChatLine) : Sheet
    data class Image(val line: ChatLine) : Sheet
    data object ChangePasscode : Sheet
    data object SetPasscode : Sheet
    data object RemovePasscode : Sheet
    data object Erase : Sheet
    data class Scan(val found: (String) -> Unit) : Sheet
    // Account recovery (SPEC §3.3).
    data object Recovery : Sheet
    data class RecoveryKey(val key: String, val rotated: Boolean = false) : Sheet
    data class RecoveryLink(val network: String, val nick: String) : Sheet
    data class RemoveDevice(val network: String, val target: String) : Sheet
}
