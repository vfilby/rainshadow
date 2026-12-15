package com.eff3.rainshadow.ui

import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.List
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.AutoAwesome
import androidx.compose.material.icons.outlined.CellTower
import androidx.compose.material.icons.outlined.Cloud
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Landscape
import androidx.compose.material.icons.outlined.Mail
import androidx.compose.material.icons.outlined.NotificationsOff
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material.icons.outlined.PersonAdd
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Tag
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.fragment.app.FragmentActivity
import com.eff3.rainshadow.core.AppModel
import com.eff3.rainshadow.core.BufferDTO
import com.eff3.rainshadow.core.Core
import com.eff3.rainshadow.core.Fmt
import com.eff3.rainshadow.core.NetworkDTO
import com.eff3.rainshadow.core.PendingJoinDTO
import com.eff3.rainshadow.core.Sheet
import com.eff3.rainshadow.core.args

/** Wide enough for the list and a conversation side by side (tablets, foldables, landscape). */
private val TwoPane = 720.dp

@Composable
fun HomeScreen(activity: FragmentActivity) {
    val selection = AppModel.selection
    val selected = selection?.let { AppModel.buffers[it]?.id }
    LaunchedEffect(selection, selected) {
        if (selection != null && selected == null) AppModel.selection = null
        AppModel.visibleBuffer = selected
    }
    BoxWithConstraints(Modifier.fillMaxSize().background(T.bg)) {
        val wide = maxWidth >= TwoPane
        if (wide) {
            Row(Modifier.fillMaxSize()) {
                Box(Modifier.width(320.dp).fillMaxHeight()) { Sidebar() }
                VerticalDivider(color = T.border)
                Box(Modifier.weight(1f).fillMaxHeight()) {
                    if (selected != null) ChatScreen(selected, showBack = false) else EmptyDetail()
                }
            }
        } else {
            if (selected != null) {
                BackHandler { AppModel.selection = null }
                ChatScreen(selected, showBack = true)
            } else {
                Sidebar()
            }
        }
        // Sheets: layers in this window (so FLAG_SECURE covers them), each keeping its
        // state while another is stacked on it.
        AppModel.sheets.forEachIndexed { i, s ->
            SheetLayer(s, wide, top = i == AppModel.sheets.lastIndex, activity)
        }
        Toast(Modifier.align(Alignment.BottomCenter).windowInsetsPadding(WindowInsets.navigationBars))
    }
}

@Composable
private fun EmptyDetail() {
    Box(Modifier.fillMaxSize().background(T.chat), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Mark(88.dp)
            Spacer(Modifier.height(12.dp))
            Text("Pick a channel or a conversation", color = T.muted)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Sidebar() {
    var addMenu by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().background(T.sidebar)) {
        TopAppBar(
            title = { Text("rainshadow", fontWeight = FontWeight.SemiBold) },
            navigationIcon = {
                IconButton(onClick = { AppModel.present(Sheet.Settings) }) { Icon(Icons.Outlined.Settings, "Settings") }
            },
            actions = {
                IconButton(onClick = { AppModel.lock() }) { Icon(Icons.Filled.Lock, "Lock now") }
                Box {
                    IconButton(onClick = { addMenu = true }, modifier = Modifier.testTag("add-network")) { Icon(Icons.Filled.Add, "Add network") }
                    DropdownMenu(addMenu, onDismissRequest = { addMenu = false }) {
                        MenuItem("Join a network", Icons.Outlined.PersonAdd) { addMenu = false; AppModel.present(Sheet.Join()) }
                        MenuItem("Create a network", Icons.Outlined.Landscape) { addMenu = false; AppModel.present(Sheet.Create()) }
                    }
                }
            },
            colors = TopAppBarDefaults.topAppBarColors(containerColor = T.sidebar),
        )
        LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 24.dp)) {
            AppModel.update?.let { u -> item { UpdateBanner(u.latest ?: "", u.url) } }
            if (AppModel.offline.isNotEmpty()) item { OfflineBanner() }
            if (AppModel.pendingJoins.isNotEmpty()) {
                item { SectionLabel("Waiting to be let in") }
                items(AppModel.pendingJoins, key = { it.id }) { PendingJoinRow(it) }
            }
            if (AppModel.forYouTotal > 0) item {
                Row(
                    Modifier.fillMaxWidth().clickable { AppModel.present(Sheet.ForYou) }.padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Outlined.AutoAwesome, null, tint = T.accent, modifier = Modifier.size(20.dp))
                    Spacer(Modifier.width(10.dp))
                    Text("For you", color = T.accent, modifier = Modifier.weight(1f))
                    Badge(AppModel.forYouTotal, strong = true)
                }
            }
            if (AppModel.networks.isEmpty()) item { WelcomeCard() }
            for (n in AppModel.networks) {
                item(key = "header:${n.id}") { NetworkHeader(n) }
                // The network's own buffer first (as on the desktop): notices and commands.
                val netBuf = AppModel.networkBuffer(n.id)
                val chans = AppModel.channels(n.id)
                val queries = AppModel.queries(n.id)
                items(listOfNotNull(netBuf) + chans + queries, key = { it.id.key }) { b -> BufferRow(b, selected = AppModel.selection == b.id.key) }
                if (chans.isEmpty() && queries.isEmpty()) item {
                    Row(
                        Modifier.fillMaxWidth().clickable { AppModel.present(Sheet.NewChannel(n.id)) }
                            .padding(horizontal = 16.dp, vertical = 12.dp).testTag("start-channel"),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Outlined.Tag, null, tint = T.dim, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(10.dp))
                        Text("Start a channel", color = T.dim)
                    }
                }
            }
        }
    }
}

@Composable
fun MenuItem(text: String, icon: ImageVector? = null, danger: Boolean = false, onClick: () -> Unit) {
    DropdownMenuItem(
        text = { Text(text, color = if (danger) T.danger else T.fg) },
        leadingIcon = icon?.let { { Icon(it, null, tint = if (danger) T.danger else T.dim) } },
        onClick = onClick,
    )
}

@Composable
fun SectionLabel(text: String) {
    Text(
        text.uppercase(), color = T.muted, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.6.sp,
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 18.dp, bottom = 6.dp),
    )
}

@Composable
private fun BufferRow(b: BufferDTO, selected: Boolean) {
    // Secret channels show a lock in place of `#`; DMs a person.
    val secret = b.id.isChannel && b.title.contains("~")
    // The network buffer's title is the network's name, which the header above shows.
    val name = when {
        b.id.isNetwork -> "Network"
        b.id.isChannel && b.title.startsWith("#") -> b.title.drop(1)
        else -> b.title
    }
    Row(
        Modifier.fillMaxWidth()
            .background(if (selected) T.raised else Transparent)
            .clickable { AppModel.selection = b.id.key }
            .padding(horizontal = 16.dp, vertical = 10.dp)
            .testTag(if (b.id.isNetwork) "network-buffer" else "buffer:${b.title}"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            when {
                b.id.isNetwork -> Icons.Outlined.CellTower
                b.id.isQuery -> Icons.Outlined.Person
                secret -> Icons.Filled.Lock
                else -> Icons.Outlined.Tag
            },
            null, tint = T.dim, modifier = Modifier.size(18.dp),
        )
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    name, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    fontWeight = if (b.unread > 0) FontWeight.SemiBold else FontWeight.Normal,
                    color = if (b.unread > 0) T.fg else T.dim,
                )
                if (b.inviteOnly) { Spacer(Modifier.width(4.dp)); Icon(Icons.Outlined.Mail, "invite-only", tint = T.faint, modifier = Modifier.size(12.dp)) }
                if (b.notify == "quiet") { Spacer(Modifier.width(4.dp)); Icon(Icons.Outlined.NotificationsOff, "quiet", tint = T.faint, modifier = Modifier.size(12.dp)) }
            }
            if (!b.group.isNullOrEmpty()) Text(b.group, color = T.faint, fontSize = 11.sp)
        }
        when {
            b.mentions > 0 || b.forYou > 0 -> Badge(maxOf(b.mentions, b.forYou), strong = true)
            b.unread > 0 -> Badge(b.unread)
        }
    }
}

@Composable
private fun NetworkHeader(n: NetworkDTO) {
    var menu by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).clickable { AppModel.present(Sheet.Network(n.id)) }, verticalAlignment = Alignment.CenterVertically) {
            Text(n.name, color = T.fg, fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
            if (n.iAmOp) Text(" @", color = T.accent, fontFamily = FontFamily.Monospace)
            // Its server is behind the newest release; Network details say which.
            AppModel.serverUpdate(n.serverUrl)?.let { latest ->
                Spacer(Modifier.width(6.dp))
                Icon(Icons.Outlined.Info, "server update $latest available", tint = T.accent, modifier = Modifier.size(16.dp).testTag("server-update"))
            }
        }
        Box {
            IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, "${n.name} actions", tint = T.dim) }
            DropdownMenu(menu, onDismissRequest = { menu = false }) {
                MenuItem("New channel", Icons.Outlined.Tag) { menu = false; AppModel.present(Sheet.NewChannel(n.id)) }
                MenuItem("Message someone", Icons.Outlined.Person) { menu = false; AppModel.present(Sheet.NewQuery(n.id)) }
                MenuItem("Browse channels", Icons.AutoMirrored.Outlined.List) { menu = false; AppModel.present(Sheet.Directory(n.id)) }
                if (n.iAmOp) MenuItem("Invite someone", Icons.Outlined.QrCode2) { menu = false; AppModel.present(Sheet.Invite(n.id)) }
                MenuItem("Network details", Icons.Outlined.Info) { menu = false; AppModel.present(Sheet.Network(n.id)) }
            }
        }
    }
}

@Composable
private fun WelcomeCard() {
    Column(
        Modifier.padding(16.dp).fillMaxWidth().background(T.raised, RoundedCornerShape(16.dp)).padding(18.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Text("No networks yet", fontSize = 20.sp, fontWeight = FontWeight.SemiBold, color = T.fg)
        Text(
            "A network starts from a link. Someone who runs a rainshadow server gives you a creation link; anyone already on a network (an op) can give you an invite link or QR code.",
            color = T.dim, fontSize = 14.sp,
        )
        PrimaryButton("Join with an invite", onClick = { AppModel.present(Sheet.Join()) }, modifier = Modifier.testTag("welcome-join"))
        OutlinedButton(
            onClick = { AppModel.present(Sheet.Create()) },
            modifier = Modifier.fillMaxWidth().testTag("welcome-create"),
        ) { Text("Create a network", color = T.fg) }
    }
}

/** Offline is weather, not an alarm (REDESIGN): rain-coloured, with a retry. */
@Composable
private fun OfflineBanner() {
    Row(
        Modifier.padding(12.dp).fillMaxWidth().background(T.rain.copy(alpha = 0.12f), RoundedCornerShape(12.dp)).padding(12.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Icon(Icons.Outlined.Cloud, null, tint = T.rain)
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)) {
            for (url in AppModel.offline.keys.sorted()) {
                val q = AppModel.offline[url] ?: 0
                Text("${Fmt.host(url)} is out of reach", fontWeight = FontWeight.Medium, color = T.fg, fontSize = 14.sp)
                Text(
                    if (q > 0) "$q message${if (q == 1) "" else "s"} waiting to go out" else "Messages will wait until it's back",
                    color = T.dim, fontSize = 12.sp,
                )
            }
        }
        TextButton(onClick = { AppModel.launch { Core.run("retry_now") } }) { Text("Retry") }
    }
}

/** A newer release: sideloaded apps hear about it nowhere else. Opens the release page. */
@Composable
private fun UpdateBanner(version: String, url: String?) {
    val context = LocalContext.current
    Row(
        Modifier.padding(12.dp).fillMaxWidth().background(T.accent.copy(alpha = 0.12f), RoundedCornerShape(12.dp)).padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text("rainshadow $version is available", color = T.fg, fontWeight = FontWeight.Medium, fontSize = 14.sp)
            Text("Download the APK from the release page and install it over this one.", color = T.dim, fontSize = 12.sp)
        }
        if (url != null) TextButton(onClick = {
            AppModel.beginExcursion()
            runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
        }) { Text("Open") }
    }
}

@Composable
private fun PendingJoinRow(j: PendingJoinDTO) {
    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
            Spacer(Modifier.width(8.dp))
            Text("Joining as ${j.nick}", color = T.fg, fontSize = 14.sp, modifier = Modifier.weight(1f))
            TextButton(onClick = {
                AppModel.launch {
                    Core.run("cancel_join", args("id" to j.id))
                    AppModel.refreshPendingJoins()
                }
            }) { Text("Cancel", color = T.danger) }
        }
        j.linkCode?.let { code ->
            // SPEC §3.2: adding this device; the other device lets it in once this is typed there.
            Text("Type this code on your other device:", color = T.dim, fontSize = 12.sp)
            Text("${code.take(3)} ${code.drop(3)}", fontFamily = FontFamily.Monospace, fontSize = 28.sp, color = T.fg, modifier = Modifier.testTag("pending-join-code"))
        }
        Text("Your inviter's app lets you in when it's online. Their fingerprint:", color = T.dim, fontSize = 12.sp)
        Text(j.inviterFingerprint, fontFamily = FontFamily.Monospace, fontSize = 12.sp, color = T.fg)
    }
}

/** A sheet: full screen on phones, a centred panel over a scrim on tablets. */
@Composable
private fun SheetLayer(s: Sheet, wide: Boolean, top: Boolean, activity: FragmentActivity) {
    if (top) BackHandler { AppModel.dismiss() }
    val content: @Composable () -> Unit = { SheetContent(s, activity) }
    if (wide) {
        Box(
            Modifier.fillMaxSize().background(androidx.compose.ui.graphics.Color.Black.copy(alpha = 0.45f))
                .clickable(interactionSource = null, indication = null) { if (top) AppModel.dismiss() },
            contentAlignment = Alignment.Center,
        ) {
            Surface(
                color = T.bg, shape = RoundedCornerShape(16.dp), shadowElevation = 12.dp,
                modifier = Modifier.widthIn(max = 640.dp).fillMaxWidth(0.9f).fillMaxHeight(0.9f)
                    .clickable(interactionSource = null, indication = null) {},
            ) { CompositionLocalProvider(LocalInPanel provides true) { content() } }
        }
    } else {
        Surface(color = T.bg, modifier = Modifier.fillMaxSize()) { content() }
    }
}

@Composable
private fun SheetContent(s: Sheet, activity: FragmentActivity) {
    when (s) {
        is Sheet.Create -> CreateNetworkSheet(s.link)
        is Sheet.Join -> JoinNetworkSheet(s.link)
        Sheet.Settings -> SettingsSheet(activity)
        is Sheet.Network -> NetworkSheet(s.network)
        is Sheet.Invite -> InviteSheet(s.network)
        is Sheet.DeviceLink -> DeviceLinkSheet(s.network)
        is Sheet.NewChannel -> NewChannelSheet(s.network)
        is Sheet.NewQuery -> NewQuerySheet(s.network)
        is Sheet.Directory -> DirectorySheet(s.network)
        Sheet.ForYou -> ForYouSheet()
        is Sheet.Member -> MemberSheet(s.network, s.nick)
        is Sheet.BufferInfo -> BufferInfoSheet(s.buffer)
        is Sheet.Thread -> ThreadSheet(s.buffer, s.root)
        is Sheet.Path -> MessagePathSheet(s.line)
        is Sheet.React -> ReactionSheet(s.line)
        is Sheet.Image -> ImageSheet(s.line)
        Sheet.ChangePasscode -> ChangePasscodeSheet()
        Sheet.SetPasscode -> SetPasscodeSheet()
        Sheet.RemovePasscode -> RemovePasscodeSheet()
        Sheet.Erase -> EraseSheet()
        is Sheet.Scan -> ScannerSheet(s.found)
        Sheet.Recovery -> RecoverySheet()
        is Sheet.RecoveryKey -> RecoveryKeySheet(s.key, s.rotated)
        is Sheet.RecoveryLink -> RecoveryLinkSheet(s.network, s.nick)
        is Sheet.RemoveDevice -> RemoveDeviceSheet(s.network, s.target)
    }
}

/** A sheet shown as a panel (tablets): it sits clear of the system bars. */
val LocalInPanel = staticCompositionLocalOf { false }

@Composable
fun Divider() = HorizontalDivider(color = T.border)
