import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// What a sheet on the chat screen shows.
enum ChatSheet: Identifiable {
    case info
    case thread(ChatLine)
    case path(ChatLine)
    case react(ChatLine)
    case image(ChatLine)

    var id: String {
        switch self {
        case .info: return "info"
        case .thread(let l): return "thread:\(l.key)"
        case .path(let l): return "path:\(l.key)"
        case .react(let l): return "react:\(l.key)"
        case .image(let l): return "image:\(l.key)"
        }
    }
}

struct ChatView: View {
    @Environment(AppModel.self) private var model
    let buffer: BufferRef
    @Binding var sheet: HomeSheet?
    @State private var chatSheet: ChatSheet?
    @State private var composer = ComposerState()
    @State private var loadingOlder = false

    private var info: BufferDTO? { model.buffers[buffer.id] }
    /// Thread replies live in the thread sheet; the main list shows roots and the rest.
    private var lines: [ChatLine] { (model.lines[buffer.id] ?? []).filter { $0.replyTo == nil } }

    var body: some View {
        VStack(spacing: 0) {
            messages
            Composer(buffer: buffer, state: composer, homeSheet: $sheet, chatSheet: $chatSheet)
        }
        .background(Theme.chat)
        .navigationTitle(info?.title ?? "")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                Button { showInfo() } label: {
                    VStack(spacing: 0) {
                        Text(info?.title ?? "").font(.headline).foregroundStyle(Theme.fg).lineLimit(1)
                        if let t = subtitle {
                            Text(t).font(.caption2).foregroundStyle(Theme.muted).lineLimit(1)
                        }
                    }
                }
                .accessibilityIdentifier("chat-title")
            }
            ToolbarItem(placement: .primaryAction) {
                Button { showInfo() } label: { Image(systemName: "info.circle") }
                    .accessibilityLabel("Details")
            }
        }
        .task {
            await model.loadIfNeeded(buffer)
            model.markRead(buffer)
        }
        // Senders' pictures (SPEC §8.14), by member ID; kept current on members_changed.
        .task(id: buffer.network) { if let n = buffer.network { await model.ensureMembers(n) } }
        .sheet(item: $chatSheet) { s in
            NavigationStack {
                switch s {
                case .info: BufferInfoView(buffer: buffer, homeSheet: $sheet)
                case .thread(let root): ThreadView(buffer: buffer, root: root)
                case .path(let l): MessagePathView(line: l)
                case .react(let l): ReactionPicker(line: l)
                case .image(let l): ImageViewer(line: l)
                }
            }
            .environment(model)
            .presentationDetents(detents(s))
        }
    }

    /// Under the title: the topic, or what the network buffer is for.
    private var subtitle: String? {
        if buffer.isNetwork { return "Network notices and commands" }
        if let t = info?.topic, !t.isEmpty { return t }
        return nil
    }

    /// A network buffer's details are the network's.
    private func showInfo() {
        if buffer.isNetwork, let n = buffer.network { sheet = .network(n) } else { chatSheet = .info }
    }

    private func detents(_ s: ChatSheet) -> Set<PresentationDetent> {
        switch s {
        case .react: return [.height(260)]
        case .path: return [.medium, .large]
        default: return [.large]
        }
    }

    private var messages: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if model.hasOlder(buffer) {
                        Button {
                            Task {
                                loadingOlder = true
                                await model.loadOlder(buffer)
                                loadingOlder = false
                            }
                        } label: {
                            if loadingOlder { ProgressView() } else { Text("Load earlier messages").font(.footnote) }
                        }
                        .frame(maxWidth: .infinity)
                        .padding(12)
                    } else if model.lines[buffer.id] != nil {
                        Text(buffer.isNetwork
                            ? "What the network and its server have to say shows up here: who joined, invites accepted, your devices, problems. Commands work here too."
                            : "This is the beginning of what this device has.")
                            .font(.caption).foregroundStyle(Theme.faint)
                            .multilineTextAlignment(.center)
                            .frame(maxWidth: .infinity).padding(16)
                    }
                    // Bots at work (SPEC §8.13): under the newest shown message of their thread
                    // (replies live in the thread sheet, so that is its root here), else at the bottom.
                    let activity = model.activityPlacement(buffer, shown: lines)
                    ForEach(Array(lines.enumerated()), id: \.element.key) { i, l in
                        let prev = i > 0 ? lines[i - 1] : nil
                        if prev == nil || !Calendar.current.isDate(prev!.date, inSameDayAs: l.date) {
                            DaySeparator(date: l.date)
                        }
                        MessageRow(line: l, continued: continues(prev, l), actions: actions,
                                   activity: l.id.flatMap { activity.inline[$0.lowercased()] })
                            .id(l.key)
                    }
                    ForEach(activity.bottom, id: \.text) { a in
                        ActivityLine(text: a.text)
                            .padding(.leading, 16).padding(.vertical, 4)
                    }
                    Color.clear.frame(height: 4).id("bottom")
                }
            }
            .defaultScrollAnchor(.bottom)
            .scrollDismissesKeyboard(.interactively)
            // The bottom anchor keeps a reader at the bottom as lines arrive; my own sends
            // jump there even when scrolled up.
            .onChange(of: lines.last?.key) { _, _ in
                if lines.last?.mine == true {
                    withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo("bottom", anchor: .bottom) }
                }
            }
        }
    }

    /// Same sender within five minutes: no repeated nick header (Letter layout). A webhook
    /// entry (nick `~name`, no member behind it) is its own event: it never joins a run,
    /// so each keeps its name and time.
    private func continues(_ prev: ChatLine?, _ l: ChatLine) -> Bool {
        guard let p = prev, p.kind == .privmsg, l.kind == .privmsg, p.change == nil else { return false }
        guard let from = l.from, p.from == from else { return false }
        return l.tsMs - p.tsMs < 5 * 60 * 1000
    }

    private var actions: MessageActions {
        MessageActions(
            reply: { l in chatSheet = .thread(l) },
            react: { l in chatSheet = .react(l) },
            quickReact: { l, e in Task { await model.react(l, emoji: e) } },
            edit: { l in composer.editing = l; composer.text = l.text },
            info: { l in chatSheet = .path(l) },
            openThread: { l in chatSheet = .thread(l) },
            openImage: { l in chatSheet = .image(l) },
            markUnread: { l in
                guard let id = l.id else { return }
                Task { try? await Core.shared.run("mark_unread", ["buffer": buffer.json, "from": .s(id)]) }
            }
        )
    }
}

/// A bot's activity line (SPEC §8.13): dim, one line, plain text.
struct ActivityLine: View {
    let text: String

    var body: some View {
        Text(verbatim: text).font(.caption).italic().foregroundStyle(Theme.muted).lineLimit(1)
            .accessibilityIdentifier("activity")
            .accessibilityAddTraits(.updatesFrequently)
    }
}

struct DaySeparator: View {
    let date: Date
    var body: some View {
        HStack {
            Rectangle().fill(Theme.border).frame(height: 1)
            Text(Fmt.day(date)).font(.caption2.weight(.medium)).foregroundStyle(Theme.muted).fixedSize()
            Rectangle().fill(Theme.border).frame(height: 1)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
    }
}

struct MessageActions {
    let reply: (ChatLine) -> Void
    let react: (ChatLine) -> Void
    let quickReact: (ChatLine, String) -> Void
    let edit: (ChatLine) -> Void
    let info: (ChatLine) -> Void
    let openThread: (ChatLine) -> Void
    let openImage: (ChatLine) -> Void
    let markUnread: (ChatLine) -> Void
}

/// The reactions offered first (the desktop's picker).
let quickEmoji = ["👍", "🌊", "😂", "👀", "❤️"]

struct MessageRow: View {
    @Environment(AppModel.self) private var model
    let line: ChatLine
    var continued = false
    var inThread = false
    let actions: MessageActions
    /// Bots answering this line (SPEC §8.13): "orcabot is thinking…"; opens its thread.
    var activity: String? = nil

    var body: some View {
        if line.kind == .notice || line.change != nil {
            notice
        } else {
            message
        }
    }

    private var notice: some View {
        Text(line.text)
            .font(.caption)
            .foregroundStyle(Theme.muted)
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity)
            .padding(.horizontal, 24)
            .padding(.vertical, 4)
    }

    /// The avatar column: the sender's picture on a run's first row, room for it on the rest.
    static let avatarSize: CGFloat = 32

    private var message: some View {
        HStack(alignment: .top, spacing: 0) {
            Rectangle().fill(line.mentionsMe ? Theme.accent : .clear).frame(width: 3)
            Group {
                if continued {
                    Color.clear.frame(width: Self.avatarSize, height: 1)
                } else {
                    AvatarView(memberId: line.from, avatar: model.avatar(network: line.buffer.network, member: line.from),
                               size: Self.avatarSize, fallbackKey: line.nick)
                        .padding(.top, 6)
                }
            }
            .padding(.leading, 9)
            VStack(alignment: .leading, spacing: 3) {
                if !continued {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(line.nick).font(.subheadline.weight(.semibold)).foregroundStyle(Theme.nick(line.nick))
                            .lineLimit(1).truncationMode(.tail)
                        Text(Fmt.lineTime(line.date)).font(.caption2.monospacedDigit()).foregroundStyle(Theme.muted)
                            .lineLimit(1).fixedSize()
                    }
                    .padding(.top, 6)
                }
                if !inThread, let parent = line.replyTo {
                    ReplyQuote(buffer: line.buffer, parentId: parent)
                }
                if line.kind == .action {
                    (Text("* ").foregroundStyle(Theme.muted) + Text(line.nick).foregroundStyle(Theme.nick(line.nick)) + Text(" ") + MarkdownText.inline(line.text))
                        .italic()
                } else if !line.text.isEmpty {
                    MarkdownText(text: line.text).foregroundStyle(Theme.fg)
                }
                if let f = line.file {
                    FileView(line: line, file: f, openImage: { actions.openImage(line) })
                }
                if line.edited {
                    Text("(edited)").font(.caption2).foregroundStyle(Theme.muted)
                }
                if !line.reactions.isEmpty { reactions }
                if !inThread && line.replyCount > 0 {
                    Button { actions.openThread(line) } label: {
                        Label("\(line.replyCount) repl\(line.replyCount == 1 ? "y" : "ies")", systemImage: "arrowshape.turn.up.left.2")
                            .font(.caption.weight(.medium)).foregroundStyle(Theme.link)
                    }
                    .buttonStyle(.plain)
                }
                if !inThread, let a = activity {
                    Button { actions.openThread(line) } label: { ActivityLine(text: a) }
                        .buttonStyle(.plain)
                }
                stateView
            }
            .padding(.leading, 9)
            .padding(.trailing, 16)
            .padding(.vertical, 2)
            Spacer(minLength: 0)
        }
        .background(line.mentionsMe ? Theme.accent.opacity(0.07) : .clear)
        .contentShape(Rectangle())
        .contextMenu { menu }
        .opacity(line.state == .pending ? 0.6 : 1)
        .accessibilityElement(children: .combine)
    }

    private var reactions: some View {
        let me = model.network(line.buffer.network)?.myNick
        return FlowRow(spacing: 6) {
            ForEach(line.reactions, id: \.emoji) { r in
                let mine = me.map { r.nicks.contains($0) } ?? false
                Button { actions.quickReact(line, r.emoji) } label: {
                    Text("\(r.emoji) \(r.nicks.count)")
                        .font(.caption)
                        .padding(.horizontal, 8).padding(.vertical, 3)
                        .background(Capsule().fill(mine ? Theme.accent.opacity(0.18) : Theme.raised))
                        .overlay(Capsule().stroke(mine ? Theme.accent : Theme.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(r.emoji) by \(r.nicks.joined(separator: ", "))")
            }
        }
    }

    @ViewBuilder private var stateView: some View {
        switch line.state {
        case .sent: EmptyView()
        case .pending:
            Label("Waiting to send", systemImage: "clock").font(.caption2).foregroundStyle(Theme.rain)
        case .failed:
            VStack(alignment: .leading, spacing: 4) {
                Label("Not sent\(line.failure.map { ": \($0)" } ?? "")", systemImage: "exclamationmark.circle")
                    .font(.caption).foregroundStyle(Theme.danger)
                if let id = line.id {
                    HStack {
                        Button("Retry") {
                            Task {
                                try? await Core.shared.run("retry_pending", ["id": .s(id)])
                                try? await Core.shared.run("retry_now")
                            }
                        }
                        Button("Discard", role: .destructive) {
                            Task { try? await Core.shared.run("discard_pending", ["id": .s(id)]) }
                        }
                    }
                    .font(.caption.weight(.semibold))
                    .buttonStyle(.borderless)
                }
            }
        }
    }

    @ViewBuilder private var menu: some View {
        if line.id != nil {
            if !inThread {
                Button { actions.reply(line) } label: { Label("Reply in thread", systemImage: "arrowshape.turn.up.left") }
            }
            Menu {
                ForEach(quickEmoji, id: \.self) { e in Button(e) { actions.quickReact(line, e) } }
                Button("Other…") { actions.react(line) }
            } label: { Label("React", systemImage: "face.smiling") }
            if line.mine && line.kind != .notice && line.file == nil {
                Button { actions.edit(line) } label: { Label("Edit", systemImage: "pencil") }
            }
        }
        if !line.text.isEmpty {
            Button { Platform.copy(line.text) } label: { Label("Copy text", systemImage: "doc.on.doc") }
        }
        if line.id != nil {
            Button { actions.info(line) } label: { Label("Message info", systemImage: "info.circle") }
            Button { actions.markUnread(line) } label: { Label("Mark unread from here", systemImage: "envelope.badge") }
        }
    }
}

private struct ReplyQuote: View {
    @Environment(AppModel.self) private var model
    let buffer: BufferRef
    let parentId: String

    var body: some View {
        let p = model.line(buffer, id: parentId)
        HStack(spacing: 4) {
            Image(systemName: "arrow.turn.down.right").font(.caption2)
            Text(p.map { "\($0.nick): \($0.text)" } ?? "an earlier message").lineLimit(1)
        }
        .font(.caption)
        .foregroundStyle(Theme.muted)
    }
}

/// Wraps chips onto new lines.
struct FlowRow: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, row: CGFloat = 0, maxX: CGFloat = 0
        for s in subviews {
            let d = s.sizeThatFits(.unspecified)
            if x > 0 && x + d.width > width { x = 0; y += row + spacing; row = 0 }
            x += d.width + spacing
            row = max(row, d.height)
            maxX = max(maxX, x)
        }
        return CGSize(width: min(maxX, width), height: y + row)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, row: CGFloat = 0
        for s in subviews {
            let d = s.sizeThatFits(.unspecified)
            if x > bounds.minX && x + d.width > bounds.maxX { x = bounds.minX; y += row + spacing; row = 0 }
            s.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(d))
            x += d.width + spacing
            row = max(row, d.height)
        }
    }
}

// MARK: - Composer

@Observable
final class ComposerState {
    var text = ""
    var editing: ChatLine?
    var error: String?
    /// What a command did (not an error): `/device list`, a copied link.
    var notice: String?
    var sending: String?
}

struct Composer: View {
    @Environment(AppModel.self) private var model
    let buffer: BufferRef
    /// When set, replies go to this thread root.
    var threadRoot: ChatLine? = nil
    @Bindable var state: ComposerState
    @Binding var homeSheet: HomeSheet?
    @Binding var chatSheet: ChatSheet?
    @State private var photo: PhotosPickerItem?
    @State private var showPhotos = false
    @State private var showFiles = false
    /// `/avatar <path>`: paths mean nothing here, so the photo picker opens instead.
    @State private var avatarPhoto: PhotosPickerItem?
    @State private var showAvatarPhotos = false

    private var myNick: String { model.network(buffer.network)?.myNick ?? "" }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let e = state.editing {
                HStack {
                    Label("Editing", systemImage: "pencil").font(.caption.weight(.semibold)).foregroundStyle(Theme.accent)
                    Text(e.text).font(.caption).foregroundStyle(Theme.muted).lineLimit(1)
                    Spacer()
                    Button { state.editing = nil; state.text = "" } label: { Image(systemName: "xmark.circle.fill") }
                        .foregroundStyle(Theme.muted)
                        .accessibilityLabel("Cancel edit")
                }
            }
            if let s = state.sending {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.mini)
                    Text(s).font(.caption).foregroundStyle(Theme.muted)
                }
            }
            if let e = state.error {
                Text(e).font(.caption).foregroundStyle(Theme.danger)
            }
            if let n = state.notice {
                Text(n).font(.caption).foregroundStyle(Theme.muted).textSelection(.enabled)
            }
            HStack(alignment: .bottom, spacing: 8) {
                if canAttach {
                    Menu {
                        Button { showPhotos = true } label: { Label("Photo", systemImage: "photo") }
                        Button { showFiles = true } label: { Label("File", systemImage: "doc") }
                    } label: {
                        Image(systemName: "paperclip").font(.title3).foregroundStyle(Theme.dim).frame(width: 32, height: 36)
                    }
                    .accessibilityLabel("Attach")
                }
                ComposerField(text: $state.text, placeholder: placeholder,
                              onImage: canAttach ? { img in Task { await sendImage(img, kind: "Pasted image") } } : nil)
                    .background(RoundedRectangle(cornerRadius: 18).fill(Theme.raised))
                    .overlay(RoundedRectangle(cornerRadius: 18).stroke(Theme.border))
                    .onChange(of: state.text) { _, t in
                        state.error = nil
                        // A pasted invite link is never sent to a channel by accident.
                        if t.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix("rainshadow://") && !t.contains(" ") {
                            state.error = "That's a rainshadow link. Sending it here would share it with everyone in this conversation."
                        }
                    }
                Button { Task { await submit() } } label: {
                    Image(systemName: state.editing == nil ? "arrow.up.circle.fill" : "checkmark.circle.fill")
                        .font(.system(size: 30))
                        .foregroundStyle(canSend ? Theme.accent : Theme.faint)
                }
                .disabled(!canSend)
                .accessibilityLabel(state.editing == nil ? "Send" : "Save edit")
                .accessibilityIdentifier("send")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        // Down behind the keyboard too: its top corners are rounded, and the chat colour
        // would show in them.
        .background(Theme.bg.ignoresSafeArea(.all, edges: .bottom))
        .photosPicker(isPresented: $showPhotos, selection: $photo, matching: .images)
        .background { Color.clear.photosPicker(isPresented: $showAvatarPhotos, selection: $avatarPhoto, matching: .images) }
        .fileImporter(isPresented: $showFiles, allowedContentTypes: [.item]) { r in
            if case .success(let url) = r { Task { await sendFile(url: url) } }
        }
        .onChange(of: photo) { _, item in
            guard let item else { return }
            photo = nil
            Task { await sendPhoto(item) }
        }
        .onChange(of: avatarPhoto) { _, item in
            guard let item else { return }
            avatarPhoto = nil
            Task { await setAvatar(item) }
        }
    }

    private var placeholder: String {
        if threadRoot != nil { return "Reply in thread" }
        if buffer.isNetwork { return "Commands: /join #chan, /nick, /network invite" }
        return "Message \(model.buffers[buffer.id]?.title ?? "")"
    }

    /// Not a `/command`: the network buffer takes nothing else (as on the desktop).
    /// Files go to chats and threads alike; not while editing, and not to the network buffer.
    private var canAttach: Bool { state.editing == nil && buffer.isChat }

    private var chatOnly: CoreError {
        CoreError(kind: "usage", message: "This is the network buffer: it takes /commands. Pick a channel or a conversation to write to people.")
    }

    private var canSend: Bool {
        !state.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && state.sending == nil
            && !(state.text.hasPrefix("rainshadow://"))
    }

    private func submit() async {
        let text = state.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        state.error = nil
        state.notice = nil
        do {
            if let e = state.editing, let id = e.id {
                try await Core.shared.run("edit", ["buffer": buffer.json, "target": .s(id), "text": .s(text)])
                state.editing = nil
            } else if text.hasPrefix("/") && !text.hasPrefix("//") {
                try await runCommand(text)
            } else {
                guard buffer.isChat else { throw chatOnly }
                // `//text` sends a literal leading slash, like IRC clients.
                let t = text.hasPrefix("//") ? String(text.dropFirst()) : text
                try await model.send(buffer, text: t, replyTo: threadRoot?.id)
            }
            state.text = ""
        } catch {
            state.error = error.localizedDescription
        }
    }

    // MARK: slash commands (parsed by the shared Rust parser)

    private func runCommand(_ text: String) async throws {
        let c: ParsedCommand = try await Core.shared.call("parse_command", ["input": .s(text)])
        let net = buffer.network.map(J.s) ?? .null
        let a = c.args
        // What acts on "this channel" or "this message" has nothing to act on in the
        // network buffer (the desktop's needChat / hereChannel).
        let needsChat: Set<String> = ["say", "me", "topic", "part", "close", "kick", "rename", "mode", "group", "ungroup",
                                      "section", "section_move", "section_rename", "notify", "reply", "edit", "react", "thread", "why"]
        if !buffer.isChat && needsChat.contains(c.kind) { throw chatOnly }
        switch c.kind {
        case "say": try await model.send(buffer, text: a?.string ?? "", replyTo: threadRoot?.id)
        case "me": try await model.send(buffer, text: a?.string ?? "", replyTo: threadRoot?.id, action: true)
        case "nick": try await Core.shared.run("set_nick", ["network": net, "nick": .s(a?.string ?? "")])
        case "avatar":
            // SPEC §8.14: one picture for every network. `/avatar clear` has no args.
            if a?.string == nil {
                try await model.clearAvatar()
                state.notice = "Your picture is back to the default on every network."
            } else {
                state.notice = "Pick a photo for your picture. It also lives in Settings."
                showAvatarPhotos = true
            }
        case "topic":
            if let t = a?.string { try await Core.shared.run("set_topic", ["channel": buffer.json, "topic": .s(t)]) }
            else { chatSheet = .info }
        case "join":
            guard let n = buffer.network else { break }
            _ = try await model.joinOrCreate(network: n, name: a?["channel"]?.string ?? "", secret: a?["closed"]?.bool ?? false)
        case "part", "close":
            try await Core.shared.run("part", ["buffer": buffer.json, "reason": .opt(a?.string)])
        case "query":
            let _: BufferRef = try await Core.shared.call("open_query", ["network": net, "nick": .s(a?.string ?? "")])
        case "msg":
            let target = a?["target"]?.string ?? ""
            let b: BufferRef = target.hasPrefix("#")
                ? try await Core.shared.call("resolve_channel", ["network": net, "input": .s(target)])
                : try await Core.shared.call("open_query", ["network": net, "nick": .s(target)])
            try await model.send(b, text: a?["text"]?.string ?? "")
        case "invite":
            var ch = buffer
            if let name = a?["channel"]?.string { ch = try await Core.shared.call("resolve_channel", ["network": net, "input": .s(name)]) }
            try await Core.shared.run("invite", ["channel": ch.json, "nick": .s(a?["nick"]?.string ?? "")])
        case "kick":
            try await Core.shared.run("kick", ["channel": buffer.json, "nick": .s(a?["nick"]?.string ?? ""), "reason": .opt(a?["reason"]?.string)])
        case "network_kick":
            try await Core.shared.run("kick_from_network", ["network": net, "nick": .s(a?["nick"]?.string ?? ""), "reason": .opt(a?["reason"]?.string)])
        case "op", "deop":
            try await Core.shared.run("set_op", ["network": net, "nick": .s(a?.string ?? ""), "grant": .b(c.kind == "op")])
        case "rename":
            let _: BufferRef = try await Core.shared.call("rename_channel", ["channel": buffer.json, "newName": .s(a?.string ?? "")])
        case "mode":
            if let invite = a?.bool { try await Core.shared.run("set_channel_invite_only", ["channel": buffer.json, "inviteOnly": .b(invite)]) }
            else { chatSheet = .info }
        case "group": try await Core.shared.run("set_channel_group", ["channel": buffer.json, "group": .opt(a?.string)])
        case "ungroup": try await Core.shared.run("set_channel_group", ["channel": buffer.json, "group": .null])
        // My own sidebar layout (SPEC §8.10); in the network buffer, /move moves the network.
        case "move":
            if buffer.isNetwork { try await Core.shared.run("step_network", ["network": net, "up": .b(a?.bool ?? true)]) }
            else { try await Core.shared.run("step_channel", ["channel": buffer.json, "up": .b(a?.bool ?? true)]) }
        case "section": try await Core.shared.run("move_channel", ["channel": buffer.json, "section": .s(a?.string ?? ""), "before": .null])
        case "section_move", "section_rename":
            let current = model.buffers[buffer.id].flatMap(\.section) ?? ""
            if current.isEmpty { throw CoreError(kind: "usage", message: "This channel is in the unnamed section at the top. Put it in one with /section <name>.") }
            if c.kind == "section_move" {
                try await Core.shared.run("step_section", ["network": net, "name": .s(current), "up": .b(a?.bool ?? true)])
            } else {
                try await Core.shared.run("rename_section", ["network": net, "from": .s(current), "to": .s(a?.string ?? "")])
            }
        case "layout_reset":
            try await Core.shared.run("reset_layout", ["network": net])
            state.notice = "Your layout in this network is back to the shared groups, on all your devices."
        case "notify":
            let level = ["all": "all", "you": "for_you", "quiet": "quiet"][a?.string ?? ""] ?? "all"
            if a?.string == nil { chatSheet = .info } else {
                try await Core.shared.run("set_notify", ["buffer": buffer.json, "level": .s(level)])
            }
        case "names", "whois", "verify", "unverify":
            // The network buffer's members are the network's.
            if buffer.isNetwork, let n = buffer.network { homeSheet = .network(n) } else { chatSheet = .info }
        case "list": if let n = buffer.network { homeSheet = .directory(n) }
        case "network_invite", "network_invite_note": if let n = buffer.network { homeSheet = .invite(n) }
        case "network_join": homeSheet = .join(link: a?["link"]?.string ?? "")
        // Several devices per person (SPEC §3.2).
        case "device_add": homeSheet = .join(link: a?.string ?? "")
        case "device_link":
            // The sheet makes the link and shows it as a QR code, with a Copy button.
            if let n = buffer.network { homeSheet = .deviceLink(n, details: false) }
        case "device_list":
            let ds: [DeviceDTO] = try await Core.shared.call("devices", ["network": net])
            state.notice = ds.map { "\($0.name)  \($0.fingerprint)\($0.thisDevice ? "  (this device)" : "")" }.joined(separator: "\n")
        case "device_remove":
            let target = a?["target"]?.string ?? ""
            do {
                try await Core.shared.run("remove_device", ["network": net, "fingerprint": .s(target), "recoveryKey": .opt(a?["key"]?.string)])
                state.notice = "Device removed. Members' apps take it out of your channels within seconds."
            } catch let e as CoreError where e.kind == "recovery_key_required" {
                // SPEC §3.3: gating is on here, so the removal wants the recovery key.
                if let n = buffer.network { homeSheet = .removeDevice(n, target: target) }
            }
        // Account recovery (SPEC §3.3).
        case "network_recover": homeSheet = .join(link: a?["link"]?.string ?? "")
        case "recovery_setup":
            let data = try await Core.shared.raw("recovery_setup", [:], body: nil)
            homeSheet = .recoveryKey(String(decoding: data, as: UTF8.self), rotated: false)
        case "recovery_status", "recovery_rotate": homeSheet = .recovery
        case "recovery_gating":
            let on = a?["on"]?.bool ?? true
            do {
                try await Core.shared.run("set_recovery_gating", ["on": .b(on), "recoveryKey": .opt(a?["key"]?.string)])
                state.notice = on ? "Removing one of your devices now takes your recovery key." : "Your devices can remove each other again without the key."
            } catch let e as CoreError where e.kind == "recovery_key_required" {
                homeSheet = .recovery
            }
        case "recovery_link":
            if let n = buffer.network { homeSheet = .recoveryLink(n, nick: a?.string ?? "") }
        case "recovery_forget":
            try await Core.shared.run("forget_recovery_key")
            state.notice = "Forgot the recovery key held in memory."
        case "recovery_skip":
            try await Core.shared.run("skip_recovery")
            state.notice = "rainshadow won't suggest a recovery key again on this phone. Settings has it any time."
        case "device_confirm":
            // SPEC §3.2: the code the new device shows; a device link adds nobody until then.
            try await model.confirmDeviceLink(code: a?.string ?? "")
            state.notice = "Adding the device that showed that code. It joins in a moment."
        case "notify_block":
            let nick = a?["nick"]?.string ?? ""
            let block = a?["block"]?.bool ?? true
            try await Core.shared.run("set_wake_blocked", ["buffer": buffer.json, "nick": .s(nick), "blocked": .b(block)])
            state.notice = block
                ? "\(nick) can no longer wake this phone through this conversation. They aren't told."
                : "\(nick) can wake this phone through this conversation again."
        case "device_name":
            try await Core.shared.run("set_device_name", ["name": .s(a?.string ?? "")])
            state.notice = "Your other devices will call this one \(a?.string ?? "")."
        case "device_history":
            // The core says in this conversation how it goes: asked, no answer yet, what arrived.
            try await Core.shared.run("request_history", ["network": net, "buffer": buffer.json, "days": .i(a?.int ?? 30)])

        case "network_create": homeSheet = .create(link: a?["link"]?.string ?? "")
        case "network_leave", "network_list": if let n = buffer.network { homeSheet = .network(n) }
        case "catch_up": homeSheet = .forYou
        case "done": try await Core.shared.run("mark_all_read", ["network": net])
        case "poll": try await Core.shared.run("poll_now")
        case "dev": model.devMode = a?.bool ?? !model.devMode
        case "reply", "edit", "react", "thread", "why":
            let prefix = a?["prefix"]?.string ?? a?.string ?? ""
            let id: String = try await Core.shared.call("resolve_msgid", ["buffer": buffer.json, "prefix": .s(prefix)])
            guard let l = model.line(buffer, id: id) else { throw CoreError(kind: "invalid", message: "that message isn't loaded here") }
            switch c.kind {
            case "reply": try await model.send(buffer, text: a?["text"]?.string ?? "", replyTo: id)
            case "edit": try await Core.shared.run("edit", ["buffer": buffer.json, "target": .s(id), "text": .s(a?["text"]?.string ?? "")])
            case "react": await model.react(l, emoji: a?["emoji"]?.string ?? "👍")
            case "thread": chatSheet = .thread(l)
            default: chatSheet = .path(l)
            }
        case "help":
            throw CoreError(kind: "usage", message: "Commands work as in the terminal and desktop clients: /me /join /part /topic /nick /query /msg /invite /kick /op /rename /mode /group /section /move /notify /list /names /done /dev …")
        default:
            throw CoreError(kind: "usage", message: "/\(c.kind.replacingOccurrences(of: "_", with: " ")) isn't available on iPhone yet.")
        }
    }

    // MARK: files

    private func sendPhoto(_ item: PhotosPickerItem) async {
        guard let data = try? await item.loadTransferable(type: Data.self) else {
            state.error = "Couldn't read that photo."
            return
        }
        guard let img = UIImage(data: data) else {
            state.error = "That photo couldn't be prepared."
            return
        }
        await sendImage(img, kind: "Photo")
    }

    /// A picked or pasted image, re-encoded as JPEG: drops EXIF/GPS and other metadata it carries.
    private func sendImage(_ img: UIImage, kind: String) async {
        guard let jpeg = img.jpegData(compressionQuality: 0.85) else {
            state.error = "That image couldn't be prepared."
            return
        }
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd HH.mm.ss"
        await upload(name: "\(kind) \(f.string(from: Date())).jpg", data: jpeg)
    }

    private func setAvatar(_ item: PhotosPickerItem) async {
        guard let data = try? await item.loadTransferable(type: Data.self) else {
            state.error = "Couldn't read that photo."
            return
        }
        state.sending = "Setting your picture…"
        defer { state.sending = nil }
        do {
            try await model.setAvatar(photo: data)
            state.notice = "Your picture is set. It shows beside your nick on every network."
        } catch {
            state.error = error.localizedDescription
        }
    }

    private func sendFile(url: URL) async {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
        if size > 64 * 1024 * 1024 {
            state.error = "Files can be at most 64 MB."
            return
        }
        guard let data = try? Data(contentsOf: url) else {
            state.error = "Couldn't read that file."
            return
        }
        await upload(name: url.lastPathComponent, data: data)
    }

    private func upload(name: String, data: Data) async {
        let caption = state.text.trimmingCharacters(in: .whitespacesAndNewlines)
        state.sending = "Encrypting and uploading \(name)…"
        defer { state.sending = nil }
        do {
            let _: String = try await Core.shared.call("send_file",
                ["buffer": buffer.json, "name": .s(name), "caption": .s(caption), "replyTo": .opt(threadRoot?.id)], body: data)
            state.text = ""
        } catch {
            state.error = error.localizedDescription
        }
    }
}
