package com.eff3.rainshadow.ui

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.AddReaction
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.MarkEmailUnread
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.exifinterface.media.ExifInterface
import com.eff3.rainshadow.core.AppModel
import com.eff3.rainshadow.core.BufferRef
import com.eff3.rainshadow.core.ChatLine
import com.eff3.rainshadow.core.Core
import com.eff3.rainshadow.core.CoreError
import com.eff3.rainshadow.core.DeviceDTO
import com.eff3.rainshadow.core.FileDTO
import com.eff3.rainshadow.core.Fmt
import com.eff3.rainshadow.core.ImageCache
import com.eff3.rainshadow.core.ParsedCommand
import com.eff3.rainshadow.core.Platform
import com.eff3.rainshadow.core.Sheet
import com.eff3.rainshadow.core.args
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ChatScreen(buffer: BufferRef, showBack: Boolean) {
    val info = AppModel.buffers[buffer.key]
    val composer = remember(buffer.key) { ComposerState() }
    LaunchedEffect(buffer.key) {
        AppModel.loadIfNeeded(buffer)
        AppModel.markRead(buffer)
        AppModel.loadMembersIfNeeded(buffer)
    }
    // A network buffer's details are the network's.
    val details = if (buffer.isNetwork && buffer.network != null) Sheet.Network(buffer.network) else Sheet.BufferInfo(buffer)
    // Under the title: the topic, or what the network buffer is for.
    val subtitle = if (buffer.isNetwork) "Network notices and commands" else info?.topic?.takeIf { it.isNotEmpty() }
    Column(Modifier.fillMaxSize().background(T.chat).imePadding()) {
        TopAppBar(
            navigationIcon = {
                if (showBack) IconButton(onClick = { AppModel.selection = null }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
            },
            title = {
                Column(Modifier.clickable { AppModel.present(details) }.testTag("chat-title")) {
                    Text(info?.title ?: "", maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                    if (subtitle != null) Text(subtitle, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 12.sp, color = T.muted)
                }
            },
            actions = {
                IconButton(onClick = { AppModel.present(details) }) { Icon(Icons.Outlined.Info, "Details") }
            },
            colors = TopAppBarDefaults.topAppBarColors(containerColor = T.bg),
        )
        // Thread replies live in the thread sheet; the main list shows roots and the rest.
        val lines = AppModel.lines[buffer.key].orEmpty().filter { it.replyTo == null }
        Messages(buffer, lines, Modifier.weight(1f), composer)
        Composer(buffer, composer, threadRoot = null)
    }
}

@Composable
private fun Messages(buffer: BufferRef, lines: List<ChatLine>, modifier: Modifier, composer: ComposerState) {
    val state = rememberLazyListState()
    val scope = rememberCoroutineScope()
    var loadingOlder by remember { mutableStateOf(false) }
    val newest = lines.lastOrNull()
    // Newest at the bottom (reversed list). A reader at the bottom stays there as lines
    // arrive; my own sends jump there even when scrolled up.
    // Bots at work (SPEC §8.13): under the newest shown message of their thread (replies live
    // in the thread sheet, so that is its root here), else at the bottom.
    val activity = AppModel.activityPlacement(buffer, lines)
    val tail = activity.bottom.size
    LaunchedEffect(newest?.key) {
        if (newest != null && (state.firstVisibleItemIndex <= 1 + tail || newest.mine)) state.animateScrollToItem(0)
    }
    // A bottom activity row coming or going keeps a reader at the bottom there.
    LaunchedEffect(tail) {
        if (state.firstVisibleItemIndex <= 1) state.scrollToItem(0)
    }
    val reversed = lines.asReversed()
    LazyColumn(modifier.fillMaxWidth(), state = state, reverseLayout = true) {
        // reversed: the first items are the bottom of the list
        for ((text, root) in activity.bottom.asReversed()) {
            item(key = "activity ${root ?: ""}") {
                ActivityLine(text, Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
            }
        }
        itemsIndexed(reversed, key = { _, l -> l.key }) { i, l ->
            val prev = reversed.getOrNull(i + 1) // the one above it
            Column {
                if (prev == null || Fmt.dayOf(prev.instant) != Fmt.dayOf(l.instant)) DaySeparator(l)
                MessageRow(l, continued = continues(prev, l), inThread = false, composer = composer,
                    activity = l.id?.let { activity.inline[it.lowercase()] })
            }
        }
        item(key = "top") {
            when {
                AppModel.hasOlder(buffer) -> Box(Modifier.fillMaxWidth().padding(12.dp), contentAlignment = Alignment.Center) {
                    if (loadingOlder) CircularProgressIndicator(Modifier.size(20.dp))
                    else TextButton(onClick = {
                        scope.launch { loadingOlder = true; AppModel.loadOlder(buffer); loadingOlder = false }
                    }) { Text("Load earlier messages", fontSize = 13.sp) }
                }
                AppModel.lines[buffer.key] != null -> Text(
                    if (buffer.isNetwork) "What the network and its server have to say shows up here: who joined, invites accepted, your devices, problems. Commands work here too."
                    else "This is the beginning of what this device has.",
                    color = T.faint, fontSize = 12.sp, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(16.dp),
                )
            }
        }
    }
}

/** Same sender within five minutes: no repeated nick header (Letter layout). A webhook entry
 *  (nick `~name`, no member behind it) is its own event: it never joins a run, so each keeps
 *  its name and time. */
private fun continues(prev: ChatLine?, l: ChatLine): Boolean {
    if (prev == null || prev.kind != "privmsg" || l.kind != "privmsg" || prev.change != null) return false
    if (l.from == null || prev.from != l.from) return false
    return l.tsMs - prev.tsMs < 5 * 60 * 1000
}

@Composable
private fun DaySeparator(l: ChatLine) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).height(1.dp).background(T.border))
        Text(Fmt.day(l.instant), color = T.muted, fontSize = 11.sp, fontWeight = FontWeight.Medium, modifier = Modifier.padding(horizontal = 8.dp))
        Box(Modifier.weight(1f).height(1.dp).background(T.border))
    }
}

/** The avatar beside a message's nick. */
private val AVATAR_ROW = 34.dp

/** The reactions offered first (the desktop's picker). */
val quickEmoji = listOf("👍", "🌊", "😂", "👀", "❤️")

@OptIn(ExperimentalFoundationApi::class, ExperimentalLayoutApi::class)
@Composable
fun MessageRow(line: ChatLine, continued: Boolean, inThread: Boolean, composer: ComposerState, activity: String? = null) {
    if (line.kind == "notice" || line.change != null) {
        Text(
            line.text, color = T.muted, fontSize = 12.sp, textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 4.dp),
        )
        return
    }
    var menu by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.fillMaxWidth()
                .background(if (line.mentionsMe) T.accent.copy(alpha = 0.07f) else Color.Transparent)
                .combinedClickable(onClick = {}, onLongClick = { menu = true })
                .alpha(if (line.state == "pending") 0.6f else 1f),
        ) {
            Box(Modifier.width(3.dp).heightIn(min = 24.dp).background(if (line.mentionsMe) T.accent else Color.Transparent))
            // The sender's picture on the head row; continuation rows keep the text aligned.
            Spacer(Modifier.width(9.dp))
            if (continued) Spacer(Modifier.width(AVATAR_ROW))
            else Avatar(line.from ?: line.nick, AppModel.sender(line)?.avatar, AVATAR_ROW, Modifier.padding(top = 8.dp))
            Column(Modifier.weight(1f).padding(start = 10.dp, end = 16.dp, top = 2.dp, bottom = 2.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                if (!continued) {
                    Row(Modifier.padding(top = 6.dp), verticalAlignment = Alignment.Bottom) {
                        Text(
                            line.nick, color = nickColor(line.nick), fontWeight = FontWeight.SemiBold, fontSize = 14.sp,
                            maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false),
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(Fmt.lineTime(line.instant), color = T.muted, fontSize = 11.sp, maxLines = 1, softWrap = false)
                    }
                }
                if (!inThread && line.replyTo != null) ReplyQuote(line.buffer, line.replyTo)
                if (line.kind == "action") {
                    val nickC = nickColor(line.nick)
                    val p = T
                    Text(buildAnnotatedString {
                        withStyle(SpanStyle(color = p.muted)) { append("* ") }
                        withStyle(SpanStyle(color = nickC)) { append(line.nick) }
                        append(" ")
                        append(Markdown.inline(line.text, p.link, p.muted, p.sunk))
                    }, color = T.fg, fontStyle = FontStyle.Italic, fontSize = 15.sp)
                } else if (line.text.isNotEmpty()) {
                    MarkdownText(line.text)
                }
                line.file?.let { FileView(line, it) }
                if (line.edited) Text("(edited)", color = T.muted, fontSize = 11.sp)
                if (line.reactions.isNotEmpty()) {
                    val me = AppModel.network(line.buffer.network)?.myNick
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        for (r in line.reactions) {
                            val mine = me != null && me in r.nicks
                            Text(
                                "${r.emoji} ${r.nicks.size}", fontSize = 13.sp, color = T.fg,
                                modifier = Modifier.clip(CircleShape)
                                    .background(if (mine) T.accent.copy(alpha = 0.18f) else T.raised)
                                    .border(1.dp, if (mine) T.accent else T.border, CircleShape)
                                    .clickable { AppModel.react(line, r.emoji) }
                                    .padding(horizontal = 8.dp, vertical = 3.dp),
                            )
                        }
                    }
                }
                if (!inThread && line.replyCount > 0) {
                    Row(
                        Modifier.clickable { AppModel.present(Sheet.Thread(line.buffer, line)) }.padding(vertical = 2.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.AutoMirrored.Filled.Reply, null, tint = T.link, modifier = Modifier.size(14.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("${line.replyCount} repl${if (line.replyCount == 1) "y" else "ies"}", color = T.link, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                    }
                }
                // Bots answering this line: tapping it opens the thread.
                if (!inThread && activity != null) {
                    ActivityLine(activity, Modifier.clickable { AppModel.present(Sheet.Thread(line.buffer, line)) }.padding(vertical = 2.dp))
                }
                LineState(line)
            }
        }
        DropdownMenu(menu, onDismissRequest = { menu = false }) {
            val close = { menu = false }
            if (line.id != null) {
                if (!inThread) MenuItem("Reply in thread", Icons.AutoMirrored.Filled.Reply) { close(); AppModel.present(Sheet.Thread(line.buffer, line)) }
                Row(Modifier.padding(horizontal = 8.dp)) {
                    for (e in quickEmoji) TextButton(onClick = { close(); AppModel.react(line, e) }) { Text(e, fontSize = 18.sp) }
                }
                MenuItem("Other reaction…", Icons.Outlined.AddReaction) { close(); AppModel.present(Sheet.React(line)) }
                if (line.mine && line.kind != "notice" && line.file == null) {
                    MenuItem("Edit", Icons.Outlined.Edit) { close(); composer.editing = line; composer.text = line.text }
                }
            }
            if (line.text.isNotEmpty()) MenuItem("Copy text", Icons.Outlined.ContentCopy) { close(); Platform.copy(line.text) }
            if (line.id != null) {
                MenuItem("Message info", Icons.Outlined.Info) { close(); AppModel.present(Sheet.Path(line)) }
                if (!inThread) MenuItem("Mark unread from here", Icons.Outlined.MarkEmailUnread) {
                    close()
                    AppModel.launch { Core.run("mark_unread", args("buffer" to line.buffer, "from" to line.id)) }
                }
            }
        }
    }
}

/** A bot's activity line (SPEC §8.13): dim, one line, plain text, announced politely. */
@Composable
fun ActivityLine(text: String, modifier: Modifier = Modifier) {
    Text(
        text, color = T.muted, fontSize = 12.sp, fontStyle = FontStyle.Italic, maxLines = 1, overflow = TextOverflow.Ellipsis,
        modifier = modifier.semantics { liveRegion = LiveRegionMode.Polite }.testTag("activity"),
    )
}

@Composable
private fun LineState(line: ChatLine) {
    when (line.state) {
        "pending" -> Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Outlined.Schedule, null, tint = T.rain, modifier = Modifier.size(12.dp))
            Spacer(Modifier.width(4.dp))
            Text("Waiting to send", color = T.rain, fontSize = 11.sp)
        }
        "failed" -> Column {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.ErrorOutline, null, tint = T.danger, modifier = Modifier.size(14.dp))
                Spacer(Modifier.width(4.dp))
                Text("Not sent${line.failure?.let { ": $it" } ?: ""}", color = T.danger, fontSize = 12.sp)
            }
            line.id?.let { id ->
                Row {
                    TextButton(onClick = {
                        AppModel.launch {
                            Core.run("retry_pending", args("id" to id))
                            Core.run("retry_now")
                        }
                    }) { Text("Retry", fontSize = 12.sp) }
                    TextButton(onClick = { AppModel.launch { Core.run("discard_pending", args("id" to id)) } }) {
                        Text("Discard", color = T.danger, fontSize = 12.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun ReplyQuote(buffer: BufferRef, parentId: String) {
    val p = AppModel.line(buffer, parentId)
    Row(verticalAlignment = Alignment.CenterVertically) {
        Icon(Icons.AutoMirrored.Filled.Reply, null, tint = T.muted, modifier = Modifier.size(12.dp))
        Spacer(Modifier.width(4.dp))
        Text(p?.let { "${it.nick}: ${it.text}" } ?: "an earlier message", color = T.muted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

// ----- composer -----

@Stable
class ComposerState {
    var text by mutableStateOf("")
    var editing by mutableStateOf<ChatLine?>(null)
    var error by mutableStateOf<String?>(null)
    /** What a command did (not an error): `/device list`. */
    var notice by mutableStateOf<String?>(null)
    var sending by mutableStateOf<String?>(null)
}

@Composable
fun Composer(buffer: BufferRef, state: ComposerState, threadRoot: ChatLine?) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var attach by remember { mutableStateOf(false) }
    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) scope.launch { sendPhoto(context, uri, buffer, state, threadRoot) }
    }
    val files = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) scope.launch { sendFile(context, uri, buffer, state, threadRoot) }
    }
    val pickAvatar = rememberAvatarPicker(
        onBusy = { state.sending = if (it) "Setting your picture…" else null },
        onError = { e -> if (e != null) state.error = e else state.notice = "Your picture is set, on every network." },
    )
    val trimmed = state.text.trim()
    // A pasted invite or device link is never sent to a conversation by accident.
    val isLink = trimmed.startsWith("rainshadow://") && !trimmed.contains(" ")
    val canSend = trimmed.isNotEmpty() && state.sending == null && !isLink
    Column(
        Modifier.fillMaxWidth().background(T.bg).navigationBarsPadding().padding(horizontal = 12.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        state.editing?.let { e ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.Edit, null, tint = T.accent, modifier = Modifier.size(14.dp))
                Spacer(Modifier.width(4.dp))
                Text("Editing", color = T.accent, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.width(8.dp))
                Text(e.text, color = T.muted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                IconButton(onClick = { state.editing = null; state.text = "" }) { Icon(Icons.Filled.Close, "Cancel edit", tint = T.muted) }
            }
        }
        state.sending?.let {
            Row(verticalAlignment = Alignment.CenterVertically) {
                CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 2.dp)
                Spacer(Modifier.width(6.dp))
                Text(it, color = T.muted, fontSize = 12.sp)
            }
        }
        if (isLink) Text("That's a rainshadow link. Sending it here would share it with everyone in this conversation.", color = T.danger, fontSize = 12.sp)
        state.error?.let { Text(it, color = T.danger, fontSize = 12.sp) }
        state.notice?.let { Text(it, color = T.muted, fontSize = 12.sp) }
        Row(verticalAlignment = Alignment.Bottom) {
            if (threadRoot == null && state.editing == null && buffer.isChat) {
                Box {
                    IconButton(onClick = { attach = true }) { Icon(Icons.Filled.AttachFile, "Attach", tint = T.dim) }
                    DropdownMenu(attach, onDismissRequest = { attach = false }) {
                        MenuItem("Photo", Icons.Outlined.Image) {
                            attach = false
                            AppModel.beginExcursion()
                            photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                        }
                        MenuItem("File", Icons.Outlined.Description) {
                            attach = false
                            AppModel.beginExcursion()
                            files.launch(arrayOf("*/*"))
                        }
                    }
                }
            }
            OutlinedTextField(
                value = state.text,
                onValueChange = { state.text = it; state.error = null },
                placeholder = {
                    Text(
                        when {
                            threadRoot != null -> "Reply in thread"
                            buffer.isNetwork -> "Commands: /join #chan, /nick, /network invite"
                            else -> "Message ${AppModel.buffers[buffer.key]?.title ?: ""}"
                        },
                    )
                },
                maxLines = 6,
                shape = RoundedCornerShape(20.dp),
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedContainerColor = T.raised, unfocusedContainerColor = T.raised,
                    focusedBorderColor = T.border, unfocusedBorderColor = T.border,
                ),
                modifier = Modifier.weight(1f).testTag("composer"),
            )
            IconButton(
                onClick = { scope.launch { submit(buffer, state, threadRoot, pickAvatar) } }, enabled = canSend,
                modifier = Modifier.testTag("send"),
            ) {
                Icon(
                    if (state.editing == null) Icons.AutoMirrored.Filled.Send else Icons.Filled.Check,
                    if (state.editing == null) "Send" else "Save edit",
                    tint = if (canSend) T.accent else T.faint,
                )
            }
        }
    }
}

private suspend fun submit(buffer: BufferRef, state: ComposerState, threadRoot: ChatLine?, pickAvatar: () -> Unit) {
    val text = state.text.trim()
    if (text.isEmpty()) return
    state.error = null
    state.notice = null
    try {
        val e = state.editing
        if (e?.id != null) {
            Core.run("edit", args("buffer" to buffer, "target" to e.id, "text" to text))
            state.editing = null
        } else if (text.startsWith("/") && !text.startsWith("//")) {
            runCommand(text, buffer, state, threadRoot, pickAvatar)
        } else {
            if (!buffer.isChat) throw chatOnly()
            // `//text` sends a literal leading slash, like IRC clients.
            AppModel.send(buffer, if (text.startsWith("//")) text.drop(1) else text, threadRoot?.id)
        }
        state.text = ""
    } catch (e: CoreError) {
        state.error = e.message
    } catch (e: Exception) {
        state.error = e.message
    }
}

private val NEEDS_CHAT = setOf(
    "say", "me", "topic", "part", "close", "kick", "rename", "mode", "group", "ungroup", "notify", "reply", "edit", "react", "thread", "why",
)

/** Not a `/command`: the network buffer takes nothing else (as on the desktop). */
private fun chatOnly() = CoreError("usage", "This is the network buffer: it takes /commands. Pick a channel or a conversation to write to people.")

/** Slash commands, parsed by the shared Rust parser (as in the iOS app). */
private suspend fun runCommand(text: String, buffer: BufferRef, state: ComposerState, threadRoot: ChatLine?, pickAvatar: () -> Unit) {
    val c: ParsedCommand = Core.call("parse_command", args("input" to text))
    val net = buffer.network
    // What acts on "this channel" or "this message" has nothing to act on in the network
    // buffer (the desktop's needChat / hereChannel).
    if (!buffer.isChat && c.kind in NEEDS_CHAT) throw chatOnly()
    when (c.kind) {
        "say" -> AppModel.send(buffer, c.string ?: "", threadRoot?.id)
        "me" -> AppModel.send(buffer, c.string ?: "", threadRoot?.id, action = true)
        "nick" -> Core.run("set_nick", args("network" to net, "nick" to (c.string ?: "")))
        "topic" -> c.string?.let { Core.run("set_topic", args("channel" to buffer, "topic" to it)) } ?: AppModel.present(Sheet.BufferInfo(buffer))
        "join" -> if (net != null) AppModel.select(AppModel.joinOrCreate(net, c.field("channel") ?: "", c.flag("closed") ?: false))
        "part", "close" -> Core.run("part", args("buffer" to buffer, "reason" to c.string))
        "query" -> if (net != null) AppModel.select(Core.call("open_query", args("network" to net, "nick" to (c.string ?: ""))))
        "msg" -> {
            val target = c.field("target") ?: ""
            val b: BufferRef = if (target.startsWith("#")) Core.call("resolve_channel", args("network" to net, "input" to target))
            else Core.call("open_query", args("network" to net, "nick" to target))
            AppModel.send(b, c.field("text") ?: "")
        }
        "invite" -> {
            val ch: BufferRef = c.field("channel")?.let { Core.call("resolve_channel", args("network" to net, "input" to it)) } ?: buffer
            Core.run("invite", args("channel" to ch, "nick" to (c.field("nick") ?: "")))
        }
        "kick" -> Core.run("kick", args("channel" to buffer, "nick" to (c.field("nick") ?: ""), "reason" to c.field("reason")))
        "network_kick" -> Core.run("kick_from_network", args("network" to net, "nick" to (c.field("nick") ?: ""), "reason" to c.field("reason")))
        "op", "deop" -> Core.run("set_op", args("network" to net, "nick" to (c.string ?: ""), "grant" to (c.kind == "op")))
        "rename" -> Core.call<BufferRef>("rename_channel", args("channel" to buffer, "newName" to (c.string ?: "")))
        "mode" -> c.bool?.let { Core.run("set_channel_invite_only", args("channel" to buffer, "inviteOnly" to it)) } ?: AppModel.present(Sheet.BufferInfo(buffer))
        "group" -> Core.run("set_channel_group", args("channel" to buffer, "group" to c.string))
        "ungroup" -> Core.run("set_channel_group", args("channel" to buffer, "group" to null))
        "notify" -> {
            val s = c.string
            if (s == null) AppModel.present(Sheet.BufferInfo(buffer))
            else Core.run("set_notify", args("buffer" to buffer, "level" to (mapOf("all" to "all", "you" to "for_you", "quiet" to "quiet")[s] ?: "all")))
        }
        // The network buffer's members are the network's.
        "names", "whois", "verify", "unverify" -> AppModel.present(if (buffer.isNetwork && net != null) Sheet.Network(net) else Sheet.BufferInfo(buffer))
        "list" -> net?.let { AppModel.present(Sheet.Directory(it)) }
        "network_invite", "network_invite_note" -> net?.let { AppModel.present(Sheet.Invite(it)) }
        "network_join" -> AppModel.present(Sheet.Join(c.field("link") ?: ""))
        // Several devices per person (SPEC §3.2).
        "device_add" -> AppModel.present(Sheet.Join(c.string ?: ""))
        "device_link" -> net?.let { AppModel.present(Sheet.DeviceLink(it)) }
        "device_list" -> {
            val ds: List<DeviceDTO> = Core.call("devices", args("network" to net))
            state.notice = ds.joinToString("\n") { "${it.name}  ${it.fingerprint}${if (it.thisDevice) "  (this device)" else ""}" }
        }
        "device_remove" -> {
            val target = c.field("target") ?: ""
            try {
                Core.run("remove_device", args("network" to net, "fingerprint" to target, "recoveryKey" to c.field("key")))
                state.notice = "Device removed. Members' apps take it out of your channels within seconds."
            } catch (e: CoreError) {
                // SPEC §3.3: gating is on here, so the removal wants the recovery key.
                if (e.kind == "recovery_key_required" && net != null) AppModel.present(Sheet.RemoveDevice(net, target)) else throw e
            }
        }
        // Account recovery (SPEC §3.3).
        "network_recover" -> AppModel.present(Sheet.Join(c.field("link") ?: ""))
        "recovery_setup" -> {
            val key = Core.raw("recovery_setup").decodeToString()
            AppModel.present(Sheet.RecoveryKey(key))
        }
        "recovery_status", "recovery_rotate" -> AppModel.present(Sheet.Recovery)
        "recovery_gating" -> {
            try {
                Core.run("set_recovery_gating", args("on" to (c.flag("on") ?: true), "recoveryKey" to c.field("key")))
                state.notice = if (c.flag("on") != false) "Removing one of your devices now takes your recovery key." else "Your devices can remove each other again without the key."
            } catch (e: CoreError) {
                if (e.kind == "recovery_key_required") AppModel.present(Sheet.Recovery) else throw e
            }
        }
        "recovery_link" -> net?.let { AppModel.present(Sheet.RecoveryLink(it, c.string ?: "")) }
        "recovery_forget" -> {
            Core.run("forget_recovery_key")
            state.notice = "Forgot the recovery key held in memory."
        }
        "recovery_skip" -> {
            Core.run("skip_recovery")
            state.notice = "rainshadow won't suggest a recovery key again on this phone. Settings has it any time."
        }
        "device_confirm" -> {
            // SPEC §3.2: the code the new device shows; a device link adds nobody until then.
            AppModel.confirmDeviceLink(c.string ?: "")
            state.notice = "Adding the device that showed that code. It joins in a moment."
        }
        "notify_block" -> {
            val nick = c.field("nick") ?: ""
            val block = c.flag("block") ?: true
            if (!AppModel.pushOn) {
                state.notice = "Notifications are off on this phone, so nobody wakes it. Turn them on in Settings first."
            } else {
                Core.run("set_wake_blocked", args("buffer" to buffer, "nick" to nick, "blocked" to block))
                state.notice = if (block) "$nick can no longer wake this phone through this conversation. They aren't told."
                else "$nick can wake this phone through this conversation again."
            }
        }
        "device_name" -> {
            Core.run("set_device_name", args("name" to (c.string ?: "")))
            state.notice = "Your other devices will call this one ${c.string ?: ""}."
        }
        "device_history" -> {
            // The core says in this conversation how it goes: asked, no answer yet, what arrived.
            Core.run("request_history", args("network" to net, "buffer" to buffer, "days" to (c.int ?: 30)))
        }
        "network_create" -> AppModel.present(Sheet.Create(c.field("link") ?: ""))
        "network_leave", "network_list" -> net?.let { AppModel.present(Sheet.Network(it)) }
        "catch_up" -> AppModel.present(Sheet.ForYou)
        "done" -> Core.run("mark_all_read", args("network" to net))
        "poll" -> Core.run("poll_now")
        "dev" -> AppModel.changeDevMode(c.bool ?: !AppModel.devMode)
        // My picture (SPEC §8.14), on every network. A path means nothing on a phone: pick one.
        "avatar" -> if (c.string == null) {
            AppModel.clearAvatar()
            state.notice = "Your picture is the default orca again, on every network."
        } else {
            pickAvatar()
        }
        "reply", "edit", "react", "thread", "why" ->
            throw CoreError("usage", "Long-press a message to reply, edit, react or see its info.")
        "help" -> throw CoreError(
            "usage",
            "Commands work as in the terminal and desktop clients: /me /join /part /topic /nick /query /msg /invite /kick /op /rename /mode /group /notify /list /names /avatar /done /device /dev …",
        )
        else -> throw CoreError("usage", "/${c.kind.replace('_', ' ')} isn't available on Android yet.")
    }
}

// ----- files -----

private const val MAX_FILE = 64L * 1024 * 1024

private suspend fun upload(name: String, data: ByteArray, buffer: BufferRef, state: ComposerState, threadRoot: ChatLine?) {
    val caption = state.text.trim()
    state.sending = "Encrypting and uploading $name…"
    try {
        Core.call<String>("send_file", args("buffer" to buffer, "name" to name, "caption" to caption, "replyTo" to threadRoot?.id), body = data)
        state.text = ""
    } catch (e: Exception) {
        state.error = e.message
    } finally {
        state.sending = null
    }
}

private fun nameAndSize(context: Context, uri: Uri): Pair<String, Long> {
    var name = "file"
    var size = -1L
    context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
        if (c.moveToFirst()) {
            c.getString(0)?.let { name = it }
            if (!c.isNull(1)) size = c.getLong(1)
        }
    }
    return name to size
}

private suspend fun sendFile(context: Context, uri: Uri, buffer: BufferRef, state: ComposerState, threadRoot: ChatLine?) {
    val (name, size) = withContext(Dispatchers.IO) { runCatching { nameAndSize(context, uri) }.getOrDefault("file" to -1L) }
    if (size > MAX_FILE) {
        state.error = "Files can be at most 64 MB."
        return
    }
    val data = withContext(Dispatchers.IO) {
        runCatching { context.contentResolver.openInputStream(uri)?.use { it.readBytes() } }.getOrNull()
    }
    if (data == null || data.size > MAX_FILE) {
        state.error = if (data == null) "Couldn't read that file." else "Files can be at most 64 MB."
        return
    }
    upload(name, data, buffer, state, threadRoot)
}

/** Photos are re-encoded before sending: that drops EXIF/GPS and whatever else they carry. */
private suspend fun sendPhoto(context: Context, uri: Uri, buffer: BufferRef, state: ComposerState, threadRoot: ChatLine?) {
    val jpeg = withContext(Dispatchers.IO) {
        runCatching {
            val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return@runCatching null
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            var sample = 1
            while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 4096) sample *= 2
            var bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
                ?: return@runCatching null
            val rotation = ExifInterface(bytes.inputStream()).rotationDegrees
            if (rotation != 0) {
                bmp = Bitmap.createBitmap(bmp, 0, 0, bmp.width, bmp.height, Matrix().apply { postRotate(rotation.toFloat()) }, true)
            }
            ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.JPEG, 85, it) }.toByteArray()
        }.getOrNull()
    }
    if (jpeg == null) {
        state.error = "That photo couldn't be prepared."
        return
    }
    val stamp = LocalDateTime.now().format(DateTimeFormatter.ofPattern("yyyy-MM-dd HH.mm.ss"))
    upload("Photo $stamp.jpg", jpeg, buffer, state, threadRoot)
}

/** Decode at most ~2048 px on the long side: previews stay in memory only. */
fun decodePreview(bytes: ByteArray): Bitmap? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 2048) sample *= 2
    return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
}

@Composable
private fun FileView(line: ChatLine, file: FileDTO) {
    var image by remember(line.key) { mutableStateOf(ImageCache.get(line.key)) }
    var failed by remember(line.key) { mutableStateOf(false) }
    if (file.previewable && !failed) {
        LaunchedEffect(line.key) {
            if (image != null) return@LaunchedEffect
            val gen = ImageCache.generation
            try {
                val data = Core.raw("file_preview", args("buffer" to line.buffer, "id" to (line.id ?: "")))
                val bmp = withContext(Dispatchers.Default) { decodePreview(data) }
                if (bmp != null) { if (ImageCache.put(line.key, bmp, gen)) image = bmp } else failed = true
            } catch (e: Exception) {
                failed = true
            }
        }
        val img = image
        if (img != null) {
            Image(
                img.asImageBitmap(), "Image ${file.name}", contentScale = ContentScale.Fit,
                modifier = Modifier.widthIn(max = 280.dp).heightIn(max = 280.dp).clip(RoundedCornerShape(10.dp))
                    .clickable { AppModel.present(Sheet.Image(line)) },
            )
        } else {
            Box(Modifier.size(200.dp, 140.dp).background(T.raised, RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(Modifier.size(24.dp))
            }
        }
    } else {
        FileCard(line, file)
    }
}

@Composable
private fun FileCard(line: ChatLine, file: FileDTO) {
    var error by remember { mutableStateOf<String?>(null) }
    val export = rememberFileExport(line, file) { error = it }
    Row(
        Modifier.widthIn(max = 340.dp).background(T.raised, RoundedCornerShape(12.dp)).padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Outlined.Description, null, tint = T.dim, modifier = Modifier.size(28.dp))
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(file.name, color = T.fg, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text(Fmt.size(file.size), color = T.muted, fontSize = 12.sp)
            error?.let { Text(it, color = T.danger, fontSize = 12.sp) }
        }
        if (export.working) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
        else {
            IconButton(onClick = export.save) { Icon(Icons.Outlined.Download, "Save ${file.name}", tint = T.dim) }
            IconButton(onClick = export.share) { Icon(Icons.Outlined.Share, "Share ${file.name}", tint = T.dim) }
        }
    }
}

class FileExport(val save: () -> Unit, val share: () -> Unit, val working: Boolean)

/**
 * Nothing is opened or run from the app. Save writes the decrypted file where the user picks
 * (the system file picker); Share hands a temporary copy to the app the user picks, and the
 * copy is deleted on the next lock.
 */
@Composable
fun rememberFileExport(line: ChatLine, file: FileDTO, onError: (String?) -> Unit): FileExport {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var working by remember { mutableStateOf(false) }
    val saver = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument(file.mime.ifEmpty { "application/octet-stream" })) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            working = true
            try {
                val data = Core.raw("fetch_file", args("buffer" to line.buffer, "id" to (line.id ?: "")))
                withContext(Dispatchers.IO) { context.contentResolver.openOutputStream(uri)?.use { it.write(data) } }
                onError(null)
            } catch (e: Exception) {
                onError(e.message)
            } finally {
                working = false
            }
        }
    }
    return FileExport(
        save = {
            AppModel.beginExcursion()
            saver.launch(file.name)
        },
        share = {
            scope.launch {
                working = true
                try {
                    val data = Core.raw("fetch_file", args("buffer" to line.buffer, "id" to (line.id ?: "")))
                    val uri = withContext(Dispatchers.IO) { Platform.exportFile(file.name, data) }
                    val send = Intent(Intent.ACTION_SEND).apply {
                        type = file.mime.ifEmpty { "application/octet-stream" }
                        putExtra(Intent.EXTRA_STREAM, uri)
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    }
                    AppModel.beginExcursion()
                    context.startActivity(Intent.createChooser(send, file.name))
                    onError(null)
                } catch (e: Exception) {
                    onError(e.message)
                } finally {
                    working = false
                }
            }
        },
        working = working,
    )
}
