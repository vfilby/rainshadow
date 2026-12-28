package com.eff3.rainshadow.ui

import android.Manifest
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.fragment.app.FragmentActivity
import com.eff3.rainshadow.core.AppModel
import com.eff3.rainshadow.core.BufferRef
import com.eff3.rainshadow.core.ChannelDTO
import com.eff3.rainshadow.core.ChatLine
import com.eff3.rainshadow.core.Core
import com.eff3.rainshadow.core.CoreError
import com.eff3.rainshadow.core.Fmt
import com.eff3.rainshadow.core.RecoveryStatusDTO
import com.eff3.rainshadow.core.ImageCache
import com.eff3.rainshadow.core.MemberDTO
import com.eff3.rainshadow.core.MessagePathDTO
import com.eff3.rainshadow.core.Sheet
import com.eff3.rainshadow.core.args
import com.eff3.rainshadow.push.Notifier
import kotlinx.coroutines.launch

// ----- image -----

@Composable
fun ImageSheet(line: ChatLine) {
    val file = line.file
    var error by remember { mutableStateOf<String?>(null) }
    val export = if (file != null) rememberFileExport(line, file) { error = it } else null
    SheetScaffold(file?.name ?: "", scroll = false, actions = {
        if (export != null) IconButton(onClick = export.share) { Icon(Icons.Outlined.Share, "Share") }
    }) {
        Box(Modifier.fillMaxSize().background(Color.Black), contentAlignment = Alignment.Center) {
            ImageCache.get(line.key)?.let { Image(it.asImageBitmap(), file?.name, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize()) }
            error?.let { Text(it, color = T.danger, modifier = Modifier.align(Alignment.BottomCenter).padding(16.dp)) }
        }
    }
}

// ----- thread -----

@Composable
fun ThreadSheet(buffer: BufferRef, root: ChatLine) {
    var lines by remember { mutableStateOf(listOf(root)) }
    val composer = remember { ComposerState() }
    LaunchedEffect(buffer.key) { AppModel.loadMembersIfNeeded(buffer) }
    LaunchedEffect(AppModel.threadVersion) {
        val id = root.id ?: return@LaunchedEffect
        lines = runCatching { Core.call<List<ChatLine>>("thread", args("buffer" to buffer, "root" to id)) }.getOrNull()?.ifEmpty { null } ?: listOf(root)
        runCatching { Core.run("mark_thread_read", args("buffer" to buffer, "msg" to id)) }
    }
    SheetScaffold("Thread", scroll = false) {
        LazyColumn(Modifier.weight(1f).fillMaxWidth().background(T.chat)) {
            itemsIndexed(lines, key = { _, l -> l.key }) { i, l ->
                MessageRow(l, continued = false, inThread = true, composer = composer)
                if (i == 0) {
                    Text(
                        if (lines.size > 1) "${lines.size - 1} repl${if (lines.size == 2) "y" else "ies"}" else "No replies yet",
                        color = T.muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                    )
                    Divider()
                }
            }
            // Bots at work in this thread (SPEC §8.13), at the bottom.
            root.id?.let { id ->
                AppModel.threadActivity(buffer, id).forEachIndexed { i, a ->
                    item(key = "activity $i") { ActivityLine(a, Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) }
                }
            }
        }
        Composer(buffer, composer, threadRoot = root)
    }
}

// ----- reactions -----

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ReactionSheet(line: ChatLine) {
    var custom by remember { mutableStateOf("") }
    val more = listOf("👍", "🌊", "😂", "👀", "❤️", "🎉", "🙏", "😮", "😢", "🔥", "✅", "🌧️", "⛰️", "🌙", "🤝", "💯")
    fun pick(e: String) {
        val t = e.trim()
        if (t.isEmpty()) return
        AppModel.react(line, t)
        AppModel.dismiss()
    }
    SheetScaffold("React") {
        FormSection {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                for (e in more) TextButton(onClick = { pick(e) }) { Text(e, fontSize = 24.sp) }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Field(custom, { custom = it }, "Any emoji", Modifier.weight(1f))
                TextButton(onClick = { pick(custom) }, enabled = custom.isNotBlank()) { Text("React") }
            }
        }
    }
}

// ----- message info (/why) -----

@Composable
fun MessagePathSheet(line: ChatLine) {
    var path by remember { mutableStateOf<MessagePathDTO?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        try { path = Core.call("message_path", args("buffer" to line.buffer, "id" to (line.id ?: ""))) } catch (e: Exception) { error = e.message }
    }
    SheetScaffold("Message info") {
        path?.let { p ->
            FormSection("This message") {
                LabeledValue("From", line.nick)
                LabeledValue("Written", Fmt.dateTime(p.writtenMs))
                p.sentMs?.let { LabeledValue("Sent", Fmt.dateTime(it)) }
                LabeledValue("State", p.state)
                p.failure?.let { Text(it, color = T.danger) }
            }
            FormSection("What the server sees") {
                Text(
                    "Sealed end to end before it left the sender. ${Fmt.host(p.serverUrl)} stored an opaque blob under a rotating address and can't read it or tell who sent it.",
                    color = T.fg, fontSize = 14.sp,
                )
                LabeledValue("Server keeps it until", Fmt.dateTime(p.heldUntilMs))
            }
            FormSection("Sealed for") {
                val where = if (line.buffer.isChannel) "this channel" else if (line.buffer.isQuery) "this conversation" else "here"
                Text("The people in $where at the time.", color = T.fg, fontSize = 14.sp)
                var open by remember { mutableStateOf(false) }
                TextButton(onClick = { open = !open }) { Text(if (open) "Hide who" else "Who was that?") }
                if (open) {
                    val (names, how) = p.sealedFor.who
                    names?.let { Text(it, color = T.fg, fontSize = 14.sp) }
                    Text(how, color = T.muted, fontSize = 13.sp)
                }
            }
            FormSection("ID") { Text(p.id, fontFamily = FontFamily.Monospace, fontSize = 12.sp, color = T.fg) }
        }
        ErrorText(error)
    }
}

// ----- channel / conversation details -----

@Composable
fun BufferInfoSheet(buffer: BufferRef) {
    val info = AppModel.buffers[buffer.key]
    val net = buffer.network ?: ""
    var members by remember { mutableStateOf<List<MemberDTO>>(emptyList()) }
    var networkMembers by remember { mutableStateOf<List<MemberDTO>>(emptyList()) }
    var channel by remember { mutableStateOf<ChannelDTO?>(null) }
    var topic by remember { mutableStateOf(info?.topic ?: "") }
    var error by remember { mutableStateOf<String?>(null) }
    var confirmLeave by remember { mutableStateOf(false) }
    var addMenu by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    suspend fun load() {
        members = runCatching { Core.call<List<MemberDTO>>("names", args("buffer" to buffer)) }.getOrDefault(emptyList())
        if (buffer.isChannel) {
            networkMembers = runCatching { Core.call<List<MemberDTO>>("names", args("buffer" to BufferRef.network(net))) }.getOrDefault(emptyList())
            channel = runCatching { Core.call<List<ChannelDTO>>("list_channels", args("network" to net)) }.getOrNull()?.firstOrNull { it.buffer == buffer }
        }
    }
    fun run(method: String, a: kotlinx.serialization.json.JsonObject) = scope.launch {
        try { Core.run(method, a); load() } catch (e: Exception) { error = e.message }
    }
    LaunchedEffect(AppModel.membersVersion[buffer.key]) { load() }
    SheetScaffold(info?.title ?: "") {
        if (buffer.isChannel) FormSection("Topic", hint("/topic <text>")) {
            Field(topic, { topic = it }, "Topic", singleLine = false)
            if (topic != (info?.topic ?: "")) ActionRow("Save topic") { run("set_topic", args("channel" to buffer, "topic" to topic)) }
        }
        FormSection("Show as for you") {
            for ((level, label) in listOf("all" to "Everything new", "for_you" to "Only mentions and replies", "quiet" to "Quiet")) {
                Row(Modifier.fillMaxWidth().clickable { run("set_notify", args("buffer" to buffer, "level" to level)) }, verticalAlignment = Alignment.CenterVertically) {
                    RadioButton(selected = (info?.notify ?: "all") == level, onClick = { run("set_notify", args("buffer" to buffer, "level" to level)) })
                    Text(label, color = T.fg)
                }
            }
        }
        val c = channel
        if (c != null && buffer.isChannel) FormSection(
            footer = when {
                c.closed -> "Not listed; only members know it exists. Members add people."
                c.canManage -> "Invite-only channels stay listed, but only members can add people."
                else -> "Only the channel's creator or a network op can change this."
            },
        ) {
            LabeledValue("Kind", if (c.closed) "Secret" else if (c.inviteOnly) "Invite-only" else "Open")
            if (c.canManage && !c.closed) Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Invite-only", color = T.fg, modifier = Modifier.weight(1f))
                Switch(c.inviteOnly, { run("set_channel_invite_only", args("channel" to buffer, "inviteOnly" to it)) })
            }
        }
        FormSection("Members (${members.size})") {
            for (m in members) Box(Modifier.clickable { AppModel.present(Sheet.Member(net, m.nick)) }) { MemberRow(m) }
        }
        if (buffer.isChannel) {
            val candidates = networkMembers.filter { nm -> members.none { it.id == nm.id } }
            if (candidates.isNotEmpty()) FormSection(footer = hint("/invite <nick>")) {
                Box {
                    ActionRow("Add someone to this channel…") { addMenu = true }
                    DropdownMenu(addMenu, onDismissRequest = { addMenu = false }) {
                        for (m in candidates) MenuItem(m.nick) {
                            addMenu = false
                            run("invite", args("channel" to buffer, "nick" to m.nick))
                        }
                    }
                }
            }
        }
        ErrorText(error)
        FormSection {
            ActionRow(if (buffer.isChannel) "Leave channel" else "Close conversation", color = T.danger) { confirmLeave = true }
        }
    }
    if (confirmLeave) AlertDialog(
        onDismissRequest = { confirmLeave = false },
        title = { Text(if (buffer.isChannel) "Leave this channel?" else "Close this conversation?") },
        text = {
            Text(
                if (buffer.isChannel) "Its history on this device is removed. You can rejoin an open channel; a secret one needs someone to add you."
                else "Its history on this device is removed.",
            )
        },
        confirmButton = {
            TextButton(onClick = {
                confirmLeave = false
                scope.launch {
                    try {
                        Core.run("part", args("buffer" to buffer, "reason" to null))
                        AppModel.dismissAll()
                    } catch (e: Exception) { error = e.message }
                }
            }) { Text(if (buffer.isChannel) "Leave" else "Close", color = T.danger) }
        },
        dismissButton = { TextButton(onClick = { confirmLeave = false }) { Text("Cancel") } },
    )
}

// ----- settings -----

@Composable
private fun SwitchRow(label: String, checked: Boolean, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(label, color = if (enabled) T.fg else T.muted, modifier = Modifier.weight(1f))
        Switch(checked, onChange, enabled = enabled)
    }
}

@Composable
fun SettingsSheet(activity: FragmentActivity) {
    var error by remember { mutableStateOf<String?>(null) }
    var biometricBusy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    var pictureBusy by remember { mutableStateOf(false) }
    var pictureError by remember { mutableStateOf<String?>(null) }
    val pickPicture = rememberAvatarPicker(onBusy = { pictureBusy = it }, onError = { pictureError = it })
    LaunchedEffect(Unit) { AppModel.loadMyAvatar() }
    SheetScaffold("Settings") {
        FormSection("Your picture", "Shown beside your nick on every network.") {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Avatar(AppModel.networks.firstOrNull()?.myMember, AppModel.myAvatar, 56.dp)
                Spacer(Modifier.width(16.dp))
                Column(Modifier.weight(1f)) {
                    ActionRow("Change picture", tag = "change-picture") { if (!pictureBusy) { pictureError = null; pickPicture() } }
                    if (AppModel.myAvatar != null) ActionRow("Remove picture", color = T.danger) {
                        if (!pictureBusy) scope.launch {
                            pictureBusy = true
                            pictureError = null
                            try { AppModel.clearAvatar() } catch (e: Exception) { pictureError = e.message }
                            pictureBusy = false
                        }
                    }
                }
                if (pictureBusy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            }
            pictureError?.let { Text(it, color = T.danger, fontSize = 12.sp) }
        }
        if (!AppModel.encrypted) FormSection(
            "Security",
            "No passcode: your messages and keys on this device are protected by your phone's screen lock only, and rainshadow stays open when you leave it. A passcode encrypts them, with fingerprint or face unlock as the shortcut.",
        ) {
            ActionRow("Set a passcode…") { AppModel.present(Sheet.SetPasscode) }
        }
        else FormSection("Security", "Everything on this device is encrypted with your passcode. rainshadow locks whenever you leave it.") {
            if (AppModel.biometricOffered) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Unlock with fingerprint or face", color = T.fg, modifier = Modifier.weight(1f))
                    if (biometricBusy) CircularProgressIndicator(Modifier.padding(end = 12.dp).width(20.dp))
                    Switch(AppModel.biometricReady, { on ->
                        scope.launch {
                            biometricBusy = true
                            error = null
                            try { AppModel.setBiometric(on, activity) } catch (e: CoreError) {
                                if (e.kind != "cancelled") error = e.message
                            } catch (e: Exception) { error = e.message }
                            biometricBusy = false
                        }
                    }, enabled = !biometricBusy)
                }
            } else {
                LabeledValue("Biometric unlock", "Unavailable")
                Text(AppModel.info?.biometricUnavailableReason ?: "", color = T.muted, fontSize = 12.sp)
            }
            ActionRow("Change passcode") { AppModel.present(Sheet.ChangePasscode) }
            ActionRow("Remove passcode…") { AppModel.present(Sheet.RemovePasscode) }
            ActionRow("Lock now") { AppModel.lock() }
        }
        FormSection("Recovery", "A key shown once that takes your identity back if every device is lost, and keeps a stolen device from removing the others.") {
            ActionRow("Recovery key…") { AppModel.present(Sheet.Recovery) }
        }
        FormSection("Privacy", "With this on, Android doesn't allow screenshots or screen recordings of rainshadow, and the app switcher shows a blank card. Off, you can screenshot an error to send it to someone.") {
            SwitchRow("Block screenshots", AppModel.blockScreenshots) { AppModel.changeBlockScreenshots(it) }
        }
        NotificationsSection(activity)
        FormSection("Advanced", "Developer mode shows IDs, epochs and mailboxes in Network details (never secrets).") {
            Text("Check for messages", color = T.fg)
            for ((ms, label) in listOf(1000 to "Every second", 2000 to "Every 2 seconds", 5000 to "Every 5 seconds", 15000 to "Every 15 seconds")) {
                Row(Modifier.fillMaxWidth().clickable { AppModel.changePollMs(ms) }, verticalAlignment = Alignment.CenterVertically) {
                    RadioButton(selected = AppModel.pollMs == ms, onClick = { AppModel.changePollMs(ms) })
                    Text(label, color = T.fg)
                }
            }
            SwitchRow("Developer mode", AppModel.devMode) { AppModel.changeDevMode(it) }
        }
        FormSection("Updates", "Asks GitHub for the newest release every few hours while rainshadow is unlocked. Nothing about you is sent beyond the request itself.") {
            SwitchRow("Check for updates", AppModel.checkUpdates) { AppModel.changeCheckUpdates(it) }
        }
        ErrorText(error)
        FormSection(footer = "Removes your identity, keys, networks and history from this device. It can't be undone.") {
            ActionRow("Erase everything on this device…", color = T.danger) { AppModel.present(Sheet.Erase) }
        }
        FormSection("About") {
            LabeledValue("Version", AppModel.info?.version ?: "")
            AppModel.latestRelease?.let { LabeledValue("Newest release", it) }
            Text(
                "MLS with the X-Wing post-quantum ciphersuite, relayed through a server that stores only sealed blobs. Keys never leave this device.",
                color = T.muted, fontSize = 12.sp,
            )
        }
    }
}

/**
 * Settings → Notifications (SPEC §8.9): the same choices as the iOS app. Delivery is
 * UnifiedPush: a distributor app on the phone (ntfy, Sunup, NextPush, …) gives rainshadow
 * an endpoint, and other members' apps ask the push relay to post there when they write.
 */
@Composable
private fun NotificationsSection(activity: FragmentActivity) {
    val footer = buildString {
        append("When someone writes, their app asks rainshadow's push relay to wake this phone through your UnifiedPush app. ")
        append("The relay and that app's server see when that happens, never what was said or where. Members of each group can see that you have notifications on.")
        if (AppModel.pushWanted && AppModel.pushTier != "activity") {
            append(" Each message is its own notification, kept by Android outside rainshadow's encryption. A preview shows only when a member of that conversation signed it.")
        } else if (AppModel.pushWanted) {
            append(" The notification shade holds one entry that counts the messages since you last opened the app.")
        }
    }
    if (!AppModel.pushAvailable) {
        FormSection("Notifications", "This build wasn't set up with a push relay.") {
            LabeledValue("Notifications", "Not in this build")
        }
        return
    }
    // Android 13+: the permission first, then the distributor. Denied: the switch stays off.
    val askPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) AppModel.setPushWanted(true, activity)
        else AppModel.onPushRegistrationFailed("Android didn't allow notifications. Allow them for rainshadow in the system settings, then try again.")
    }
    FormSection("Notifications", footer) {
        SwitchRow("Notifications", AppModel.pushWanted) { on ->
            if (!on) AppModel.setPushWanted(false, activity)
            else if (Build.VERSION.SDK_INT >= 33 && !Notifier.allowed()) askPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
            else AppModel.setPushWanted(true, activity)
        }
        if (AppModel.pushWanted) {
            val problem = AppModel.pushProblem
            when {
                problem != null -> Text(problem, color = T.danger, fontSize = 12.sp)
                !AppModel.pushRegistered -> Text("Waiting for your UnifiedPush app to hand over an address…", color = T.muted, fontSize = 12.sp)
                !AppModel.pushOn -> Text("Telling the other members…", color = T.muted, fontSize = 12.sp)
            }
            val distributors = remember(AppModel.pushDistributor, AppModel.pushProblem) { AppModel.pushDistributors() }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Delivered by", color = T.fg, modifier = Modifier.weight(1f))
                Text(AppModel.pushDistributor?.let { AppModel.appName(it) } ?: "no UnifiedPush app", color = T.dim)
            }
            if (distributors.size > 1) ActionRow("Choose another app…") { AppModel.pickPushDistributor(activity) }
            Text("Notify me about", color = T.fg)
            for ((v, label) in listOf("direct" to "Mentions and direct messages", "all" to "Every message")) {
                Row(Modifier.fillMaxWidth().clickable { AppModel.changePushLevel(v) }, verticalAlignment = Alignment.CenterVertically) {
                    RadioButton(selected = AppModel.pushLevel == v, onClick = { AppModel.changePushLevel(v) })
                    Text(label, color = T.fg)
                }
            }
            Text("Notifications show", color = T.fg)
            for ((v, label) in listOf("activity" to "Only that something happened", "where" to "Network, channel and who", "full" to "The message itself")) {
                Row(Modifier.fillMaxWidth().clickable { AppModel.changePushTier(v) }, verticalAlignment = Alignment.CenterVertically) {
                    RadioButton(selected = AppModel.pushTier == v, onClick = { AppModel.changePushTier(v) })
                    Text(label, color = T.fg)
                }
            }
        }
    }
}

@Composable
private fun SecretField(value: String, onChange: (String) -> Unit, label: String) {
    androidx.compose.material3.OutlinedTextField(
        value = value, onValueChange = onChange, label = { Text(label) }, singleLine = true,
        visualTransformation = PasswordVisualTransformation(),
        keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
        modifier = Modifier.fillMaxWidth(),
    )
}

/** Settings → Recovery (SPEC §3.3): status, set up, gating, replace, forget. */
@Composable
fun RecoverySheet() {
    var status by remember { mutableStateOf<RecoveryStatusDTO?>(null) }
    var mode by remember { mutableStateOf("idle") } // idle | gating | rotate
    var gatingTo by remember { mutableStateOf(true) }
    var key by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    suspend fun refresh() {
        try { status = Core.call("recovery_status") } catch (e: Exception) { error = e.message }
    }
    LaunchedEffect(Unit) {
        while (true) { refresh(); kotlinx.coroutines.delay(5_000) }
    }
    suspend fun gating(on: Boolean, typed: String?) {
        try {
            Core.run("set_recovery_gating", args("on" to on, "recoveryKey" to typed))
            mode = "idle"; key = ""; error = null
            refresh()
        } catch (e: CoreError) {
            if (e.kind == "recovery_key_required" && typed == null) { gatingTo = on; mode = "gating"; error = null } else error = e.message
        } catch (e: Exception) { error = e.message }
    }
    SheetScaffold("Recovery") {
        val st = status
        if (st == null) {
            Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        } else if (mode == "idle") {
            if (st.setUp) {
                FormSection(
                    "Recovery key set up",
                    "If every device is lost, it brings your identity back with a recovery link from anyone on a network. If one is stolen, it is what lets the rest of your devices remove it without being removed first.",
                ) {
                    for (n in st.networks) LabeledValue(
                        n.name,
                        when {
                            n.bound -> "protected" + (if (n.gating) ", removing a device takes the key" else "")
                            n.waitingOn.isNotEmpty() -> "not yet: ${n.waitingOn.joinToString(", ")} ${if (n.waitingOn.size == 1) "runs" else "run"} an older rainshadow"
                            else -> "binding shortly"
                        },
                    )
                }
                FormSection(footer = "Off: any of your devices can remove another, so a stolen unlocked device can lock you out. Recovering always turns it back on.") {
                    SwitchRow("Removing a device asks for the key", st.gating, enabled = !busy) { on ->
                        scope.launch { busy = true; gating(on, null); busy = false }
                    }
                }
                FormSection {
                    ActionRow("Replace the key…") { mode = "rotate"; key = ""; error = null }
                    if (st.keyCached) ActionRow("Forget the key held in memory") {
                        scope.launch { try { Core.run("forget_recovery_key"); refresh() } catch (e: Exception) { error = e.message } }
                    }
                }
            } else {
                FormSection(
                    "No recovery key yet",
                    "Without one, a lost or stolen device is handled only by your other devices, and losing them all loses the identity. The key is 32 characters shown once; you write it down.",
                ) {}
                Box(Modifier.padding(16.dp)) {
                    PrimaryButton("Set up a recovery key", busy = busy, onClick = {
                        scope.launch {
                            busy = true
                            try {
                                val k = Core.raw("recovery_setup").decodeToString()
                                AppModel.present(Sheet.RecoveryKey(k))
                            } catch (e: Exception) { error = e.message } finally { busy = false }
                        }
                    })
                }
                // SPEC §3.3: offered at first use; this turns the offer off.
                if (st.suggested) FormSection(footer = "You can still set one up here any time.") {
                    ActionRow("Don't ask again", tag = "recovery-skip") {
                        scope.launch { try { Core.run("skip_recovery"); refresh() } catch (e: Exception) { error = e.message } }
                    }
                }
            }
        } else {
            FormSection(
                if (mode == "gating") "Recovery key" else "Current recovery key",
                if (mode == "gating") "Turning that ${if (gatingTo) "on" else "off"} where your identity is already bound re-signs the bindings, which takes your recovery key."
                else "A new key replaces the old one on every network where your identity is bound. The old key is needed once more.",
            ) {
                SecretField(key, { key = it }, "XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX")
            }
            ErrorText(error)
            Row(Modifier.padding(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                PrimaryButton(if (mode == "gating") (if (gatingTo) "Turn on" else "Turn off") else "Replace the key", busy = busy, enabled = key.isNotBlank(), onClick = {
                    scope.launch {
                        busy = true
                        if (mode == "gating") gating(gatingTo, key.trim())
                        else try {
                            val k = Core.raw("recovery_rotate", args("oldKey" to key.trim())).decodeToString()
                            mode = "idle"; key = ""; error = null
                            refresh()
                            AppModel.present(Sheet.RecoveryKey(k, rotated = true))
                        } catch (e: Exception) { error = e.message }
                        busy = false
                    }
                })
                TextButton(onClick = { mode = "idle"; key = ""; error = null }) { Text("Cancel") }
            }
        }
        if (mode == "idle") ErrorText(error)
        Text(hint("/recovery"), color = T.muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp))
    }
}

@Composable
fun ChangePasscodeSheet() {
    var old by remember { mutableStateOf("") }
    var new by remember { mutableStateOf("") }
    var again by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val minLen = AppModel.info?.minPasscodeLen ?: 8
    SheetScaffold("Change passcode") {
        FormSection {
            SecretField(old, { old = it }, "Current passcode")
            SecretField(new, { new = it }, "New passcode ($minLen+ characters)")
            SecretField(again, { again = it }, "New passcode again")
        }
        ErrorText(error)
        Box(Modifier.padding(16.dp)) {
            PrimaryButton("Change passcode", busy = busy, enabled = old.isNotEmpty() && new.length >= minLen && new == again, onClick = {
                scope.launch {
                    busy = true
                    try {
                        AppModel.changePasscode(old, new)
                        AppModel.dismiss()
                    } catch (e: CoreError) {
                        error = if (e.kind == "wrong_passcode") "The current passcode isn't right." else e.message
                    } finally {
                        busy = false
                    }
                }
            })
        }
    }
}

/** Settings → "Set a passcode": encrypt a data dir that has none (SPEC §9.1). */
@Composable
fun SetPasscodeSheet() {
    var new by remember { mutableStateOf("") }
    var again by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val minLen = AppModel.info?.minPasscodeLen ?: 8
    SheetScaffold("Set a passcode") {
        FormSection(footer = "It encrypts your keys and messages on this device, and rainshadow asks for it (or a fingerprint or face) whenever you come back. There is no way to recover a forgotten passcode: everything here would be gone.") {
            SecretField(new, { new = it }, "Passcode ($minLen+ characters)")
            SecretField(again, { again = it }, "Same again")
        }
        ErrorText(error)
        Box(Modifier.padding(16.dp)) {
            PrimaryButton("Encrypt with this passcode", busy = busy, enabled = new.length >= minLen && new == again, onClick = {
                scope.launch {
                    busy = true
                    try {
                        AppModel.addPasscode(new)
                        AppModel.dismiss()
                    } catch (e: CoreError) {
                        error = e.message
                    } finally {
                        busy = false
                    }
                }
            })
        }
    }
}

/** Settings → "Remove passcode": back to plaintext files, protected by the screen lock only. */
@Composable
fun RemovePasscodeSheet() {
    var passcode by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    SheetScaffold("Remove passcode") {
        FormSection {
            Text(
                "Without a passcode, your messages and keys on this device are protected by your phone's screen lock only, and rainshadow stays open when you leave it. Biometric unlock is turned off with it.",
                color = T.fg,
            )
            SecretField(passcode, { passcode = it }, "Current passcode")
        }
        ErrorText(error)
        FormSection {
            ActionRow("Remove passcode", color = if (passcode.isEmpty() || busy) T.faint else T.danger) {
                if (passcode.isEmpty() || busy) return@ActionRow
                scope.launch {
                    busy = true
                    try {
                        AppModel.removePasscode(passcode)
                        AppModel.dismiss()
                    } catch (e: CoreError) {
                        error = if (e.kind == "wrong_passcode") "That passcode isn't right." else e.message
                    } finally {
                        busy = false
                    }
                }
            }
        }
    }
}

@Composable
fun EraseSheet() {
    var passcode by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    // Erasing needs the passcode when there is one, so a passer-by can't wipe the device.
    val ready = passcode.isNotEmpty() || !AppModel.encrypted
    SheetScaffold("Erase") {
        FormSection {
            Text(
                "This removes your identity and every network, channel and message from this device. Other members keep their copies. There's no undo.",
                color = T.fg,
            )
            if (AppModel.encrypted) SecretField(passcode, { passcode = it }, "Passcode")
        }
        ErrorText(error)
        FormSection {
            ActionRow("Erase everything", color = if (!ready) T.faint else T.danger) {
                if (!ready) return@ActionRow
                scope.launch {
                    try {
                        AppModel.eraseAll(passcode)
                    } catch (e: CoreError) {
                        error = if (e.kind == "wrong_passcode") "That passcode isn't right." else e.message
                    }
                }
            }
        }
    }
}
