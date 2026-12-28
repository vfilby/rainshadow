package com.eff3.rainshadow.ui

import android.content.Intent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Chat
import androidx.compose.material.icons.automirrored.outlined.List
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material.icons.outlined.Tag
import androidx.compose.material.icons.outlined.Verified
import androidx.compose.material.icons.outlined.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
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
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.eff3.rainshadow.core.AppModel
import com.eff3.rainshadow.core.BufferRef
import com.eff3.rainshadow.core.CatchUpDTO
import com.eff3.rainshadow.core.ChannelDTO
import com.eff3.rainshadow.core.DeviceDTO
import com.eff3.rainshadow.core.HistoryTransferDTO
import com.eff3.rainshadow.core.Core
import com.eff3.rainshadow.core.CoreError
import com.eff3.rainshadow.core.DevNetworkDTO
import com.eff3.rainshadow.core.ForYouItem
import com.eff3.rainshadow.core.Fmt
import com.eff3.rainshadow.core.InviteDTO
import com.eff3.rainshadow.core.MemberDTO
import com.eff3.rainshadow.core.Platform
import com.eff3.rainshadow.core.Sheet
import com.eff3.rainshadow.core.args
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

// ----- sheet scaffolding -----

/** Title bar with Close, then scrolling content. [onClose] replaces the plain dismiss for a sheet that may need to ask first. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SheetScaffold(
    title: String,
    actions: @Composable () -> Unit = {},
    scroll: Boolean = true,
    onClose: () -> Unit = { AppModel.dismiss() },
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(Modifier.fillMaxSize().background(T.bg).imePadding()) {
        TopAppBar(
            title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 18.sp, fontWeight = FontWeight.SemiBold) },
            navigationIcon = { IconButton(onClick = onClose) { Icon(Icons.Filled.Close, "Close") } },
            actions = { actions() },
            colors = TopAppBarDefaults.topAppBarColors(containerColor = T.bg),
            windowInsets = if (LocalInPanel.current) WindowInsets(0) else TopAppBarDefaults.windowInsets,
        )
        val m = Modifier.fillMaxWidth().weight(1f)
        Column(
            (if (scroll) m.verticalScroll(rememberScrollState()) else m).navigationBarsPadding().padding(bottom = 24.dp),
            content = content,
        )
    }
}

/** A titled group of rows, with an optional footnote (the iOS Form section). */
@Composable
fun FormSection(header: String? = null, footer: String? = null, content: @Composable ColumnScope.() -> Unit) {
    header?.let { SectionLabel(it) }
    Column(
        Modifier.padding(horizontal = 16.dp, vertical = if (header == null) 8.dp else 0.dp).fillMaxWidth()
            .background(T.raised, RoundedCornerShape(12.dp)).padding(horizontal = 14.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
        content = content,
    )
    footer?.let { Text(it, color = T.muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) }
}

@Composable
fun ErrorText(e: String?) {
    e?.let { Text(it, color = T.danger, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) }
}

@Composable
fun Field(value: String, onChange: (String) -> Unit, label: String, modifier: Modifier = Modifier, mono: Boolean = false, singleLine: Boolean = true, plain: Boolean = false) {
    OutlinedTextField(
        value = value, onValueChange = onChange, label = { Text(label) }, singleLine = singleLine,
        maxLines = if (singleLine) 1 else 5,
        textStyle = if (mono) androidx.compose.ui.text.TextStyle(fontFamily = FontFamily.Monospace, fontSize = 14.sp) else androidx.compose.ui.text.TextStyle.Default,
        keyboardOptions = if (plain) KeyboardOptions(autoCorrectEnabled = false, capitalization = KeyboardCapitalization.None) else KeyboardOptions.Default,
        modifier = modifier.fillMaxWidth(),
    )
}

@Composable
fun ActionRow(text: String, icon: ImageVector? = null, color: Color = T.accent, tag: String? = null, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(vertical = 6.dp).let { if (tag != null) it.testTag(tag) else it },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon?.let { Icon(it, null, tint = color, modifier = Modifier.size(20.dp)); Spacer(Modifier.width(10.dp)) }
        Text(text, color = color, fontSize = 15.sp)
    }
}

@Composable
fun LabeledValue(label: String, value: String) {
    Row(Modifier.fillMaxWidth()) {
        Text(label, color = T.fg, modifier = Modifier.weight(1f))
        Text(value, color = T.dim)
    }
}

/** "or type `/…`": every sheet names its slash command (GUI.md §4). */
fun hint(command: String) = "or type $command in any conversation"

// ----- links: paste or scan -----

/** A link field with Paste (reads the clipboard only when tapped) and Scan. */
@Composable
fun LinkField(link: String, onChange: (String) -> Unit, label: String) {
    val context = LocalContext.current
    Field(link, onChange, label, mono = true, singleLine = false, plain = true, modifier = Modifier.testTag("link-field"))
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilledTonalButton(onClick = { Platform.paste()?.trim()?.let(onChange) }) {
            Icon(Icons.Outlined.ContentPaste, null, modifier = Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text("Paste")
        }
        if (hasCamera(context)) FilledTonalButton(onClick = { AppModel.present(Sheet.Scan { onChange(it) }) }) {
            Icon(Icons.Outlined.QrCodeScanner, null, modifier = Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text("Scan QR")
        }
    }
}

// ----- create / join -----

@Composable
fun CreateNetworkSheet(initial: String) {
    var link by remember { mutableStateOf(initial) }
    var name by remember { mutableStateOf("") }
    var nick by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    SheetScaffold("Create a network") {
        FormSection("Creation link", "The server's owner makes single-use creation links (rainshadow-server ticket). It names the server; there is nothing else to set up.") {
            LinkField(link, { link = it }, "rainshadow://…/create?…")
        }
        FormSection("Network") {
            Field(name, { name = it }, "Network name", Modifier.testTag("network-name"))
            Field(nick, { nick = it }, "Your nick", Modifier.testTag("nick"), plain = true)
        }
        ErrorText(error)
        Box(Modifier.padding(16.dp)) {
            PrimaryButton("Create network", enabled = link.isNotBlank() && name.isNotBlank() && nick.isNotBlank(), busy = busy,
                modifier = Modifier.testTag("create-network"), onClick = {
                    scope.launch {
                        busy = true
                        try {
                            Core.call<String>("create_network", args("link" to link.trim(), "name" to name, "nick" to nick))
                            AppModel.reloadAll()
                            AppModel.dismiss()
                        } catch (e: CoreError) {
                            error = if (e.kind == "transport") "${e.message}\nIf the link was used or expired, ask the server's owner for a new one." else e.message
                        } finally {
                            busy = false
                        }
                    }
                })
        }
        Text(hint("/network create <link> <name> <nick>"), color = T.muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp))
    }
}

@Composable
fun JoinNetworkSheet(initial: String) {
    var link by remember { mutableStateOf(initial) }
    var nick by remember { mutableStateOf("") }
    var recoveryKey by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    // A device link (SPEC §3.2): this device becomes another device of someone already on the
    // network, so there's no nick to pick.
    val isDevice = "/device?" in link
    // A recovery link (SPEC §3.3): this device takes an identity back with its recovery key.
    val isRecover = "/recover?" in link
    SheetScaffold(if (isRecover) "Take your identity back" else "Join a network") {
        FormSection(
            if (isDevice) "Device link" else if (isRecover) "Recovery link" else "Invite link",
            if (isDevice) "From /device link on your other device. This device joins as you, with your nick, channels and the last week of history, once that device is online; your other networks follow."
            else if (isRecover) "Someone on the network made this for you. Only your recovery key can use it. When their device admits you, every other device you had there is removed."
            else "Single-use. Your inviter's app admits you when it's online; you'll see their fingerprint while you wait. Compare it with them.",
        ) {
            LinkField(link, { link = it }, "rainshadow://…")
        }
        if (!isDevice) FormSection("You", if (isRecover) "Use the nick you had; it is still yours." else null) {
            Field(nick, { nick = it }, if (isRecover) "The nick you had" else "Your nick", Modifier.testTag("nick"), plain = true)
        }
        if (isRecover) FormSection("Recovery key", "The 32 characters you wrote down when you set it up. Typos are caught; O, I and L read as 0 and 1.") {
            androidx.compose.material3.OutlinedTextField(
                value = recoveryKey, onValueChange = { recoveryKey = it }, label = { Text("XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX") }, singleLine = true,
                visualTransformation = androidx.compose.ui.text.input.PasswordVisualTransformation(),
                keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(autoCorrectEnabled = false),
                modifier = Modifier.fillMaxWidth().testTag("recovery-key"),
            )
        }
        ErrorText(error)
        Box(Modifier.padding(16.dp)) {
            PrimaryButton(if (isDevice) "Add this device" else if (isRecover) "Take it back" else "Join", busy = busy,
                enabled = link.isNotBlank() && (isDevice || nick.isNotBlank()) && (!isRecover || recoveryKey.isNotBlank()),
                modifier = Modifier.testTag("join-network"), onClick = {
                    scope.launch {
                        busy = true
                        try {
                            if (isDevice) Core.run("add_device", args("link" to link.trim()))
                            else if (isRecover) Core.run("recover_network", args("link" to link.trim(), "nick" to nick, "recoveryKey" to recoveryKey.trim()))
                            else Core.run("join_network", args("link" to link.trim(), "nick" to nick))
                            AppModel.refreshPendingJoins()
                            AppModel.dismiss()
                        } catch (e: Exception) {
                            error = e.message
                        } finally {
                            busy = false
                            recoveryKey = ""
                        }
                    }
                })
        }
        Text(hint(if (isRecover) "/network recover <link> <nick> --key <recovery key>" else "/network join <link> <nick>"), color = T.muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp))
    }
}

// ----- account recovery (SPEC §3.3) -----

/** The recovery key, shown once. Nothing stores it; the owner writes it down. */
@Composable
fun RecoveryKeySheet(key: String, rotated: Boolean) {
    var copied by remember { mutableStateOf(false) }
    var confirmClose by remember { mutableStateOf(false) }
    val close = { confirmClose = true }
    BackHandler { confirmClose = true }
    SheetScaffold(if (rotated) "Your new recovery key" else "Your recovery key", onClose = close) {
        FormSection(footer = "Write these 32 characters down and keep them somewhere safe, or put them in a password manager that isn't only on this phone. They are shown only now and stored nowhere.") {
            Text(key, fontFamily = FontFamily.Monospace, fontSize = 20.sp, color = T.fg, modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("recovery-key"))
            ActionRow(if (copied) "Copied (clears in 2 minutes)" else "Copy key", if (copied) Icons.Filled.Check else Icons.Outlined.ContentCopy, tag = "copy-recovery-key") {
                Platform.copySecret(key); copied = true
            }
        }
        FormSection("What it does") {
            Text("If every device is lost, this key and a recovery link from anyone on a network bring your identity back there: same nick, same channels.", color = T.dim, fontSize = 14.sp)
            Text("If a device is stolen, your other devices need this key before one of them can remove another, so the thief can't lock you out.", color = T.dim, fontSize = 14.sp)
            Text(
                if (rotated) "The old key stops working on each network as the new binding lands."
                else "Each network you're on is bound to it over the next minute; Settings → Recovery shows which.",
                color = T.dim, fontSize = 14.sp,
            )
        }
        Box(Modifier.padding(16.dp)) { PrimaryButton("I wrote it down", onClick = { AppModel.dismiss() }) }
    }
    if (confirmClose) AlertDialog(
        onDismissRequest = { confirmClose = false },
        title = { Text("Have you written it down?") },
        text = { Text("This is the only time the key is shown. Without it, a lost or stolen device can't be recovered from.") },
        confirmButton = { TextButton(onClick = { confirmClose = false }) { Text("Show it again") } },
        dismissButton = { TextButton(onClick = { confirmClose = false; AppModel.dismiss() }) { Text("I have it, close", color = T.danger) } },
    )
}

/** A recovery link for a member who lost every device: QR for a phone, copy for a computer. */
@Composable
fun RecoveryLinkSheet(network: String, nick: String) {
    var link by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        try { link = Core.call<String>("create_recovery_link", args("network" to network, "nick" to nick)) } catch (e: Exception) { error = e.message }
    }
    SheetScaffold("Recovery link for $nick") {
        val l = link
        if (l != null) {
            FormSection(footer = "Give it to $nick. On their new device they type their recovery key with it and are themselves again: same nick, same channels. Every device they had here is removed the moment this device admits them. Works once, for 7 days, and only with their recovery key. Keep rainshadow open until they're in: this device is the one that admits them.") {
                QrBlock(l, "Recovery link QR code")
                ActionRow(if (copied) "Copied" else "Copy recovery link", if (copied) Icons.Filled.Check else Icons.Outlined.ContentCopy, tag = "copy-recovery-link") {
                    Platform.copy(l); copied = true
                }
            }
        } else if (error == null) {
            Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        }
        ErrorText(error)
        Text(hint("/recovery link $nick"), color = T.muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp))
    }
}

/** `/device remove` where recovery gating is on: the key is needed. */
@Composable
fun RemoveDeviceSheet(network: String, target: String) {
    var key by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    SheetScaffold("Remove a device") {
        FormSection(footer = "Taking $target off ${AppModel.network(network)?.name ?: "this network"} (and every other network it's on) needs your recovery key: you turned on asking for it, so a stolen device can't remove the others.") {
            androidx.compose.material3.OutlinedTextField(
                value = key, onValueChange = { key = it }, label = { Text("Recovery key") }, singleLine = true,
                visualTransformation = androidx.compose.ui.text.input.PasswordVisualTransformation(),
                keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(autoCorrectEnabled = false),
                modifier = Modifier.fillMaxWidth().testTag("recovery-key"),
            )
        }
        ErrorText(error)
        Box(Modifier.padding(16.dp)) {
            PrimaryButton("Remove device", busy = busy, enabled = key.isNotBlank(), onClick = {
                scope.launch {
                    busy = true
                    try {
                        Core.run("remove_device", args("network" to network, "fingerprint" to target, "recoveryKey" to key.trim()))
                        AppModel.dismiss()
                    } catch (e: Exception) { error = e.message } finally { busy = false; key = "" }
                }
            })
        }
    }
}

// ----- invite and device link -----

@Composable
private fun QrBlock(link: String, description: String) {
    val bmp = remember(link) { qrBitmap(link) }
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Image(
            bmp.asImageBitmap(), description, filterQuality = FilterQuality.None,
            modifier = Modifier.widthIn(max = 260.dp).fillMaxWidth().aspectRatio(1f).background(Color.White, RoundedCornerShape(12.dp)).padding(12.dp),
            contentScale = androidx.compose.ui.layout.ContentScale.Fit,
        )
    }
}

@Composable
fun InviteSheet(network: String) {
    var note by remember { mutableStateOf("") }
    var link by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var invites by remember { mutableStateOf<List<InviteDTO>>(emptyList()) }
    var copied by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    suspend fun load() { invites = runCatching { Core.call<List<InviteDTO>>("invites", args("network" to network)) }.getOrDefault(emptyList()) }
    LaunchedEffect(Unit) { load() }
    SheetScaffold("Invite someone") {
        val l = link
        if (l != null) {
            FormSection(footer = "Single-use, valid 7 days. Best: let them scan the code in person. Keep rainshadow open (in front) until they're in: your app admits them.") {
                QrBlock(l, "Invite QR code")
                ActionRow(if (copied) "Copied (clears in 2 minutes)" else "Copy invite link", if (copied) Icons.Filled.Check else Icons.Outlined.ContentCopy) {
                    Platform.copySecret(l); copied = true
                }
                ActionRow("Share…", Icons.Outlined.Share) {
                    AppModel.beginExcursion()
                    context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).apply { type = "text/plain"; putExtra(Intent.EXTRA_TEXT, l) }, "Invite link"))
                }
                // Not selectable: copying goes through the button above (marked sensitive,
                // cleared after two minutes).
                Text(l, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = T.muted, modifier = Modifier.testTag("invite-link"))
            }
            AppModel.network(network)?.let { n ->
                FormSection("They should see this fingerprint when joining") { Text(n.myFingerprint, fontFamily = FontFamily.Monospace, color = T.fg) }
            }
        } else {
            FormSection(footer = hint("/network invite")) {
                Field(note, { note = it }, "Who is it for? (only you see this)")
                ActionRow("Make invite", Icons.Outlined.QrCode2, tag = "make-invite") {
                    scope.launch {
                        try {
                            link = Core.call<String>("create_invite", args("network" to network, "note" to note.ifBlank { null }))
                            load()
                        } catch (e: Exception) { error = e.message }
                    }
                }
            }
        }
        ErrorText(error)
        if (invites.isNotEmpty()) FormSection("Invites you made") {
            for (i in invites) Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(i.note ?: "Invite ${i.id.take(6)}", color = T.fg)
                    Text(if (i.used) "used" else "open · ${Fmt.ago(i.createdMs)}", color = T.muted, fontSize = 12.sp)
                }
                if (!i.used) TextButton(onClick = {
                    scope.launch {
                        runCatching { Core.run("revoke_invite", args("network" to network, "id" to i.id)) }
                        load()
                    }
                }) { Text("Revoke", color = T.danger) }
            }
        }
    }
}

/**
 * `/device link`: add another of my devices (SPEC §3.2). The link is made when the sheet opens
 * and shown as a QR code for another phone or tablet to scan in Join a network; a computer
 * takes the copied link in `/device add`.
 *
 * Once the new device is in, the sheet follows the history going out to it (one upload per
 * network the link replicates to, SPEC §8.10) and asks before closing while any is still on
 * its way: this app locks and stops the core soon after it leaves the foreground, so leaving
 * early strands the new device (issue #1).
 */
@Composable
fun DeviceLinkSheet(network: String) {
    var link by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var copied by remember { mutableStateOf(false) }
    /** Fingerprints I had when the link was made; null until the first list arrives. */
    var before by remember { mutableStateOf<Set<String>?>(null) }
    var arrived by remember { mutableStateOf<DeviceDTO?>(null) }
    var confirmClose by remember { mutableStateOf(false) }
    /** The code the new device shows (SPEC §3.2). */
    var code by remember { mutableStateOf("") }
    var confirming by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    /** Transfers already there when this sheet opened: not this link's. */
    val transfersBefore = remember { AppModel.historyTransfers.map { it.id }.toSet() }
    val transfers = AppModel.historyTransfers.filter { it.id !in transfersBefore }
    val sending = transfers.filter { it.open }
    val failed = transfers.filter { it.state == "failed" }
    val netsDone = transfers.filter { it.state == "done" }.map { it.network }.toSet().size
    val netsTotal = AppModel.networks.size
    // In, but still waiting on this device. Right after it arrives the first transfer may not
    // have been reported yet: that counts as owed too, so "done" never flashes.
    val owed = arrived != null && (sending.isNotEmpty() || transfers.isEmpty())
    fun netName(id: String) = AppModel.network(id)?.name ?: "a network"
    fun stateText(t: HistoryTransferDTO) = when (t.state) {
        "expected" -> "waiting for it to ask"
        "pending" -> t.error?.let { "retrying ($it)" } ?: "about to send"
        "uploading" -> "sending…"
        "done" -> "sent"
        else -> "couldn't send: ${t.error ?: "unknown error"}"
    }
    val close = { if (owed) confirmClose = true else AppModel.dismiss() }

    LaunchedEffect(Unit) {
        try { link = Core.call<String>("create_device_link", args("network" to network)) } catch (e: Exception) { error = e.message }
    }
    // Watch my device list for the new one (every 2 s, like the desktop sheet). The core
    // admits it on its own; this only notices.
    LaunchedEffect(Unit) {
        while (true) {
            runCatching { Core.call<List<DeviceDTO>>("devices", args("network" to network)) }.getOrNull()?.let { ds ->
                val b = before
                if (b == null) before = ds.map { it.fingerprint }.toSet()
                else if (arrived == null) arrived = ds.firstOrNull { !it.thisDevice && it.fingerprint !in b }
                arrived?.let { a ->
                    // its name can follow a moment after the device itself
                    arrived = ds.firstOrNull { it.fingerprint == a.fingerprint } ?: a
                    link = null
                }
            }
            delay(2_000)
        }
    }
    BackHandler(enabled = owed) { confirmClose = true }

    SheetScaffold("Add another device", onClose = close) {
        val a = arrived
        val l = link
        if (a != null) {
            FormSection {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.testTag("device-arrived")) {
                    if (owed) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp) else Icon(Icons.Filled.Check, null, tint = T.sage)
                    Text("${a.name} is in", color = T.fg, fontWeight = FontWeight.SemiBold)
                }
                when {
                    owed -> {
                        Text(
                            "Sending it your channels, direct messages and the last 7 days of history" +
                                (if (netsTotal > 1) ", network by network ($netsDone of $netsTotal done)" else "") + "…",
                            color = T.dim, fontSize = 14.sp, modifier = Modifier.testTag("device-history-sending"),
                        )
                        Text("Keep rainshadow in front until this says it's done: leaving locks the app and stops the upload.", color = T.muted, fontSize = 13.sp)
                    }
                    failed.isNotEmpty() -> Text(
                        "History for ${failed.map { netName(it.network) }.joinToString(", ")} couldn't be sent: ${failed.first().error ?: "unknown error"}. It can ask again there with /device history.",
                        color = T.danger, fontSize = 14.sp, modifier = Modifier.testTag("device-history-failed"),
                    )
                    else -> Text(
                        "It has your channels, direct messages and the last 7 days of history" +
                            (if (netsTotal > 1) " on ${if (netsDone == netsTotal) "every network" else "$netsDone of $netsTotal networks"}" else "") + ". You can close this.",
                        color = T.dim, fontSize = 14.sp, modifier = Modifier.testTag("device-history-done"),
                    )
                }
                if (netsTotal > 1) transfers.forEach { t ->
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                        Text(netName(t.network), color = T.dim, fontSize = 14.sp)
                        Text(stateText(t), color = if (t.state == "failed") T.danger else T.muted, fontSize = 14.sp)
                    }
                }
            }
        } else if (l != null) {
            FormSection(footer = "Single use, 30 minutes. On another phone: Join a network, then Scan QR. On a computer: /device add <link>. The new device then shows a 6-digit code: type it here to let it in. Keep the link between your own devices, and rainshadow open (in front) until the new device is in and this sheet says its history has been sent.") {
                QrBlock(l, "Device link QR code")
                ActionRow(if (copied) "Copied (clears in 2 minutes)" else "Copy device link", if (copied) Icons.Filled.Check else Icons.Outlined.ContentCopy, tag = "copy-device-link") {
                    Platform.copySecret(l); copied = true
                }
            }
            // SPEC §3.2: nothing is let in until the code the new device shows is typed here.
            val waiting = AppModel.deviceLinkRequests.filter { it.network == network }
            if (waiting.isNotEmpty()) {
                FormSection(
                    if (waiting.size == 1) "${waiting[0].name} asks to join as you" else "${waiting.size} devices ask to join as you",
                    "Type the 6-digit code the new device shows. If it shows none, or a different one, stop: someone else has this link.",
                ) {
                    androidx.compose.material3.OutlinedTextField(
                        value = code, onValueChange = { code = it.filter { c -> c.isDigit() || c == ' ' }.take(7) },
                        label = { Text("Code") }, singleLine = true,
                        keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(keyboardType = androidx.compose.ui.text.input.KeyboardType.Number),
                        modifier = Modifier.fillMaxWidth().testTag("device-link-code"),
                    )
                    PrimaryButton("Let it in", busy = confirming, enabled = code.filter { it.isDigit() }.length == 6, onClick = {
                        scope.launch {
                            confirming = true
                            error = null
                            try {
                                AppModel.confirmDeviceLink(code.filter { it.isDigit() })
                                code = ""
                            } catch (e: Exception) { error = e.message } finally { confirming = false }
                        }
                    }, modifier = Modifier.testTag("device-link-confirm-code"))
                }
            }
            AppModel.network(network)?.let { n ->
                FormSection("The new device should show this fingerprint") { Text(n.myFingerprint, fontFamily = FontFamily.Monospace, color = T.fg) }
            }
        } else if (error == null) {
            Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        }
        ErrorText(error)
    }
    if (confirmClose) AlertDialog(
        onDismissRequest = { confirmClose = false },
        title = { Text("History is still being sent") },
        text = { Text("If you leave now, ${arrived?.name ?: "the new device"} gets the rest the next time both devices are online. Staying here a little longer finishes it.") },
        confirmButton = { TextButton(onClick = { confirmClose = false }) { Text("Keep open") } },
        dismissButton = { TextButton(onClick = { confirmClose = false; AppModel.dismiss() }) { Text("Close anyway", color = T.danger) } },
    )
}

// ----- channels and people -----

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NewChannelSheet(network: String) {
    var name by remember { mutableStateOf("") }
    var secret by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val clean = name.trim().let { if (it.startsWith("#")) it else "#$it" }
    SheetScaffold("New channel") {
        FormSection {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (secret) Icon(Icons.Filled.Lock, null, tint = T.muted) else Text("#", color = T.muted, fontSize = 20.sp)
                Spacer(Modifier.width(8.dp))
                // Channel names have no spaces: typing one gives a dash.
                Field(name, { name = it.replace(Regex("""\s"""), "-") }, "channel", Modifier.testTag("channel-name"), plain = true)
            }
        }
        FormSection(footer = if (secret) "Never listed; its name is hidden from everyone outside it. Members add people." else "Listed in the directory; anyone on the network can join.") {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                SegmentedButton(!secret, { secret = false }, SegmentedButtonDefaults.itemShape(0, 2)) { Text("Open") }
                SegmentedButton(secret, { secret = true }, SegmentedButtonDefaults.itemShape(1, 2)) { Text("Secret") }
            }
        }
        ErrorText(error)
        Box(Modifier.padding(16.dp)) {
            PrimaryButton(if (secret) "Create secret channel" else "Create or join", enabled = clean.length >= 2, modifier = Modifier.testTag("create-channel"), onClick = {
                scope.launch {
                    try { AppModel.select(AppModel.joinOrCreate(network, clean, secret)) } catch (e: Exception) { error = e.message }
                }
            })
        }
        Text(hint(if (secret) "/join $clean secret" else "/join $clean"), color = T.muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp))
    }
}

@Composable
fun NewQuerySheet(network: String) {
    var members by remember { mutableStateOf<List<MemberDTO>>(emptyList()) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) { members = runCatching { Core.call<List<MemberDTO>>("names", args("buffer" to BufferRef.network(network))) }.getOrDefault(emptyList()) }
    SheetScaffold("Message someone") {
        ErrorText(error)
        FormSection {
            for (m in members.filter { !it.isMe }) {
                Box(Modifier.clickable {
                    scope.launch {
                        try { AppModel.select(Core.call("open_query", args("network" to network, "nick" to m.nick))) } catch (e: Exception) { error = e.message }
                    }
                }) { MemberRow(m) }
            }
            if (members.size <= 1) Text("Nobody else is on this network yet. Invite someone first.", color = T.muted)
        }
    }
}

@Composable
fun DirectorySheet(network: String) {
    var channels by remember { mutableStateOf<List<ChannelDTO>>(emptyList()) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(AppModel.directoryVersion[network]) {
        try { channels = Core.call("list_channels", args("network" to network)) } catch (e: Exception) { error = e.message }
    }
    SheetScaffold("Channels") {
        ErrorText(error)
        FormSection {
            for (c in channels) Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        if (c.closed) { Icon(Icons.Filled.Lock, null, tint = T.dim, modifier = Modifier.size(14.dp)); Spacer(Modifier.width(4.dp)) }
                        Text(c.display, color = T.fg, fontWeight = FontWeight.Medium)
                        if (c.inviteOnly) { Spacer(Modifier.width(6.dp)); Text("invite-only", color = T.muted, fontSize = 11.sp) }
                    }
                    if (c.topic.isNotEmpty()) Text(c.topic, color = T.dim, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    val meta = listOfNotNull(c.memberCount?.let { "$it member${if (it == 1) "" else "s"}" }, c.group).joinToString(" · ")
                    if (meta.isNotEmpty()) Text(meta, color = T.muted, fontSize = 11.sp)
                }
                when {
                    c.joined && c.buffer != null -> OutlinedButton(onClick = { AppModel.select(c.buffer) }) { Text("Open") }
                    c.inviteOnly -> {}
                    else -> FilledTonalButton(onClick = {
                        scope.launch {
                            try { AppModel.select(Core.call("join_channel", args("network" to network, "name" to c.name))) } catch (e: Exception) { error = e.message }
                        }
                    }) { Text("Join") }
                }
            }
            if (channels.isEmpty()) Text("No channels yet.", color = T.muted)
        }
    }
}

@Composable
fun MemberRow(m: MemberDTO) {
    Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Avatar(m.id, m.avatar, 28.dp)
        Spacer(Modifier.width(8.dp))
        Text(if (m.op) "@" else " ", fontFamily = FontFamily.Monospace, color = T.accent)
        Spacer(Modifier.width(4.dp))
        Text(
            m.nick, color = nickColor(m.nick), fontWeight = if (m.isMe) FontWeight.SemiBold else FontWeight.Normal,
            maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false),
        )
        if (m.isMe) { Spacer(Modifier.width(6.dp)); Text("you", color = T.muted, fontSize = 12.sp) }
        Spacer(Modifier.weight(1f))
        when (m.compared.state) {
            "yes" -> Icon(Icons.Outlined.Verified, "fingerprint compared", tint = T.sage, modifier = Modifier.size(18.dp))
            "key_changed" -> Icon(Icons.Outlined.Warning, "key changed", tint = T.danger, modifier = Modifier.size(18.dp))
        }
    }
}

// ----- network -----

@Composable
fun NetworkSheet(network: String) {
    val n = AppModel.network(network)
    var members by remember { mutableStateOf<List<MemberDTO>>(emptyList()) }
    var nick by remember(n?.myNick) { mutableStateOf(n?.myNick ?: "") }
    var confirmLeave by remember { mutableStateOf(false) }
    var leaveNeedsKey by remember { mutableStateOf(false) }
    var leaveKey by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var dev by remember { mutableStateOf<DevNetworkDTO?>(null) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(AppModel.membersVersion["net:$network"]) {
        members = runCatching { Core.call<List<MemberDTO>>("names", args("buffer" to BufferRef.network(network))) }.getOrDefault(emptyList())
        if (AppModel.devMode) dev = runCatching { Core.call<DevNetworkDTO>("dev_info", args("network" to network)) }.getOrNull()
    }
    if (n == null) {
        SheetScaffold("Network") { Text("You're no longer on this network.", color = T.muted, modifier = Modifier.padding(20.dp)) }
        return
    }
    SheetScaffold(n.name) {
        FormSection("Network") {
            LabeledValue("Name", n.name)
            LabeledValue("Server", Fmt.host(n.serverUrl))
            LabeledValue("Server version", AppModel.serverVersion(n.serverUrl) ?: "not known yet")
            AppModel.serverUpdate(n.serverUrl)?.let { latest -> Row {
                Icon(Icons.Outlined.Info, null, tint = T.accent, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("rainshadow $latest is out. Whoever runs ${Fmt.host(n.serverUrl)} can update it; until then everything keeps working.", color = T.accent, fontSize = 12.sp)
            } }
            if (!n.serverUrl.startsWith("https://")) Row {
                Icon(Icons.Outlined.Warning, null, tint = T.rain, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("This server isn't using TLS. Messages are still end-to-end encrypted, but your network can see when you talk to it.", color = T.rain, fontSize = 12.sp)
            }
            LabeledValue("Members", "${n.memberCount}")
        }
        FormSection("You", "Read it aloud with someone to check nobody is in the middle. They compare it with what their app shows for you.") {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Field(nick, { nick = it }, "Nick", Modifier.weight(1f), plain = true)
                if (nick != n.myNick && nick.isNotBlank()) TextButton(onClick = {
                    scope.launch { try { Core.run("set_nick", args("network" to network, "nick" to nick)) } catch (e: Exception) { error = e.message } }
                }) { Text("Save") }
            }
            Text("Your fingerprint", color = T.muted, fontSize = 12.sp)
            Text(n.myFingerprint, fontFamily = FontFamily.Monospace, color = T.fg, modifier = Modifier.clickable { Platform.copy(n.myFingerprint) })
        }
        FormSection {
            if (n.iAmOp) ActionRow("Invite someone", Icons.Outlined.QrCode2) { AppModel.present(Sheet.Invite(network)) }
            ActionRow("Add another device", Icons.Outlined.QrCode2) { AppModel.present(Sheet.DeviceLink(network)) }
            ActionRow("Browse channels", Icons.AutoMirrored.Outlined.List) { AppModel.present(Sheet.Directory(network)) }
            ActionRow("New channel", Icons.Outlined.Tag) { AppModel.present(Sheet.NewChannel(network)) }
        }
        FormSection("People") {
            for (m in members) Box(Modifier.clickable { AppModel.present(Sheet.Member(network, m.nick)) }) { MemberRow(m) }
        }
        val d = dev
        if (AppModel.devMode && d != null) DevSection(d)
        ErrorText(error)
        FormSection(footer = hint("/network leave")) {
            ActionRow("Leave ${n.name}", color = T.danger) { confirmLeave = true }
        }
    }
    if (confirmLeave) AlertDialog(
        onDismissRequest = { confirmLeave = false },
        title = { Text("Leave ${n.name}?") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("You leave every channel and conversation in it. Getting back in needs a new invite.")
                if (leaveNeedsKey) {
                    Text("Your other devices are on this network and removing them takes your recovery key (SPEC §3.3).", color = T.muted, fontSize = 13.sp)
                    androidx.compose.material3.OutlinedTextField(
                        value = leaveKey, onValueChange = { leaveKey = it }, label = { Text("Recovery key") }, singleLine = true,
                        visualTransformation = androidx.compose.ui.text.input.PasswordVisualTransformation(),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        },
        confirmButton = {
            TextButton(enabled = !leaveNeedsKey || leaveKey.isNotBlank(), onClick = {
                scope.launch {
                    try {
                        Core.run("leave_network", args("network" to network, "recoveryKey" to leaveKey.trim().ifEmpty { null }))
                        confirmLeave = false
                        AppModel.dismiss()
                    } catch (e: CoreError) {
                        if (e.kind == "recovery_key_required") leaveNeedsKey = true else { confirmLeave = false; error = e.message }
                    } catch (e: Exception) { confirmLeave = false; error = e.message }
                    leaveKey = ""
                }
            }) { Text("Leave network", color = T.danger) }
        },
        dismissButton = { TextButton(onClick = { confirmLeave = false }) { Text("Cancel") } },
    )
}

@Composable
private fun DevSection(dev: DevNetworkDTO) {
    FormSection("Developer (no secrets)") {
        @Composable fun row(k: String, v: String) = Column {
            Text(k, color = T.muted, fontSize = 11.sp)
            Text(v, fontFamily = FontFamily.Monospace, fontSize = 12.sp, color = T.fg)
        }
        row("network id", dev.networkId)
        row("server network", dev.serverNetwork)
        row("generation / epoch", "${dev.generation} / ${dev.epoch}")
        row("write key id", "${dev.writeKeyId}${if (dev.keyRegistered) "" else " (unregistered)"}")
        row("network mailbox", dev.networkMailbox.stored)
        for (g in dev.groups) row("${g.title} · ${g.kind}", "epoch ${g.epoch} · ${g.members} members\n${g.groupId}")
    }
}

// ----- a person -----

@Composable
fun MemberSheet(network: String, nick: String) {
    var member by remember { mutableStateOf<MemberDTO?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var confirmKick by remember { mutableStateOf(false) }
    var reason by remember { mutableStateOf("") }
    val scope = rememberCoroutineScope()
    suspend fun load() {
        try { member = Core.call("whois", args("network" to network, "nick" to nick)) } catch (e: Exception) { error = e.message }
    }
    fun mark(on: Boolean) = scope.launch {
        try {
            if (on) member = Core.call("mark_compared", args("network" to network, "nick" to nick))
            else { Core.run("unmark_compared", args("network" to network, "nick" to nick)); load() }
        } catch (e: Exception) { error = e.message }
    }
    // Again when the network's members change (a new picture, too).
    LaunchedEffect(AppModel.membersVersion["net:$network"]) { load() }
    SheetScaffold(nick) {
        member?.let { m ->
            FormSection {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Avatar(m.id, m.avatar, 56.dp)
                    Spacer(Modifier.width(12.dp))
                    Text(m.nick, color = nickColor(m.nick), fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
                    if (m.op) {
                        Spacer(Modifier.width(8.dp))
                        Text("op", color = T.dim, fontSize = 12.sp, modifier = Modifier.background(T.bg, RoundedCornerShape(50)).padding(horizontal = 8.dp, vertical = 2.dp))
                    }
                }
            }
            FormSection("Fingerprint", "Compare it with ${m.nick} in person or on a call. Marking it is only for you; nobody is told.") {
                Text(m.fingerprint, fontFamily = FontFamily.Monospace, color = T.fg)
                when (m.compared.state) {
                    "yes" -> {
                        Text("You compared it ${Fmt.ago(m.compared.atMs ?: 0)}", color = T.sage)
                        ActionRow("Forget that we compared") { mark(false) }
                    }
                    "key_changed" -> {
                        Text("Their key changed since you compared it ${Fmt.ago(m.compared.atMs ?: 0)}. Compare again.", color = T.danger)
                        ActionRow("We compared the new one", Icons.Outlined.Verified) { mark(true) }
                    }
                    else -> ActionRow("We compared it: it matches", Icons.Outlined.Verified) { mark(true) }
                }
            }
            if (!m.isMe) {
                FormSection {
                    ActionRow("Message ${m.nick}", Icons.AutoMirrored.Outlined.Chat) {
                        scope.launch {
                            try { AppModel.select(Core.call("open_query", args("network" to network, "nick" to nick))) } catch (e: Exception) { error = e.message }
                        }
                    }
                }
                FormSection(footer = "For when ${m.nick} lost every device or had one stolen: only their recovery key can use the link.") {
                    ActionRow("Make a recovery link for ${m.nick}", Icons.Outlined.QrCode2) { AppModel.present(Sheet.RecoveryLink(network, nick)) }
                }
                if (AppModel.network(network)?.iAmOp == true) FormSection("Op") {
                    ActionRow(if (m.op) "Remove op" else "Make op") {
                        scope.launch {
                            try { Core.run("set_op", args("network" to network, "nick" to m.nick, "grant" to !m.op)); load() } catch (e: Exception) { error = e.message }
                        }
                    }
                    ActionRow("Remove from network…", color = T.danger) { confirmKick = true }
                }
            }
        }
        ErrorText(error)
    }
    if (confirmKick) AlertDialog(
        onDismissRequest = { confirmKick = false },
        title = { Text("Remove $nick from the network?") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("They're taken out of every channel and conversation, and the network's keys change so they can't read on.")
                Field(reason, { reason = it }, "Reason (optional)")
            }
        },
        confirmButton = {
            TextButton(onClick = {
                confirmKick = false
                scope.launch {
                    try { Core.run("kick_from_network", args("network" to network, "nick" to nick, "reason" to reason.ifBlank { null })) } catch (e: Exception) { error = e.message }
                }
            }) { Text("Remove", color = T.danger) }
        },
        dismissButton = { TextButton(onClick = { confirmKick = false }) { Text("Cancel") } },
    )
}

// ----- for you -----

@Composable
fun ForYouSheet() {
    var items by remember { mutableStateOf<List<ForYouItem>>(emptyList()) }
    LaunchedEffect(Unit) { items = runCatching { Core.call<CatchUpDTO>("catch_up", args("limit" to 20)).forYou }.getOrDefault(emptyList()) }
    SheetScaffold("For you", actions = {
        TextButton(onClick = { AppModel.launch { Core.run("mark_all_read", args("network" to null)); items = emptyList() } }) { Text("Mark all read") }
    }) {
        FormSection {
            for (item in items) Column(Modifier.fillMaxWidth().clickable { AppModel.select(item.line.buffer) }.padding(vertical = 4.dp)) {
                Row {
                    Text(AppModel.buffers[item.line.buffer.key]?.title ?: "", color = T.fg, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.width(6.dp))
                    Text(item.reason.label, color = T.accent, fontSize = 12.sp, modifier = Modifier.weight(1f))
                    Text(Fmt.lineTime(item.line.instant), color = T.muted, fontSize = 11.sp, maxLines = 1)
                }
                Row {
                    Text(item.line.nick, color = nickColor(item.line.nick), fontSize = 14.sp)
                    Spacer(Modifier.width(8.dp))
                    Text(item.line.text, color = T.fg, fontSize = 14.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
                }
            }
            if (items.isEmpty()) Text("Nothing new for you.", color = T.muted)
        }
    }
}
