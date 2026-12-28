import PhotosUI
import ImageIO
import SwiftUI
import UIKit

// MARK: - Files

/// Decode an inline image at most 2048 px on the long side, as the Android app does. The
/// thumbnail path never builds the full-size bitmap, so a 16 MB file that claims 8192 × 8192
/// (the core's cap) costs at most a 2048² bitmap, not 256 MB; `UIImage(data:)` would decode
/// it whole when first drawn. Always from the image itself, never an embedded thumbnail
/// (which could show something else).
nonisolated func decodePreview(_ data: Data, maxPixels: Int = 2048) -> UIImage? {
    let source: [CFString: Any] = [kCGImageSourceShouldCache: false]
    guard let src = CGImageSourceCreateWithData(data as CFData, source as CFDictionary) else { return nil }
    let thumbnail: [CFString: Any] = [
        kCGImageSourceCreateThumbnailFromImageAlways: true,
        kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceThumbnailMaxPixelSize: maxPixels,
        kCGImageSourceShouldCacheImmediately: true,
    ]
    guard let cg = CGImageSourceCreateThumbnailAtIndex(src, 0, thumbnail as CFDictionary) else { return nil }
    return UIImage(cgImage: cg)
}

/// Decrypted image previews, in memory only (never written to disk), dropped on lock.
@MainActor
enum ImageCache {
    private static var images: [String: UIImage] = [:]
    /// Bumped by `clear`: a preview fetched before a lock isn't kept after it.
    private(set) static var generation = 0
    static func get(_ k: String) -> UIImage? { images[k] }
    static func put(_ k: String, _ i: UIImage, generation g: Int) -> Bool {
        guard g == generation else { return false }
        if images.count > 60 { images.removeAll() }
        images[k] = i
        return true
    }
    static func clear() {
        images.removeAll()
        generation &+= 1
    }
}

struct FileView: View {
    let line: ChatLine
    let file: FileDTO
    let openImage: () -> Void
    @State private var image: UIImage?
    @State private var failed = false
    @State private var share: URL?
    @State private var working = false
    @State private var error: String?

    var body: some View {
        if file.previewable && !failed {
            Group {
                if let image {
                    Button(action: openImage) {
                        Image(uiImage: image).resizable().scaledToFit()
                            .frame(maxWidth: 280, maxHeight: 280, alignment: .leading)
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Image \(file.name)")
                } else {
                    RoundedRectangle(cornerRadius: 10).fill(Theme.raised)
                        .frame(width: 200, height: 140)
                        .overlay(ProgressView())
                }
            }
            .task(id: line.key) { await loadPreview() }
        } else {
            card
        }
    }

    private var card: some View {
        HStack(spacing: 12) {
            Image(systemName: "doc").font(.title2).foregroundStyle(Theme.dim)
            VStack(alignment: .leading, spacing: 2) {
                Text(file.name).font(.subheadline.weight(.medium)).lineLimit(2)
                Text(Fmt.size(file.size)).font(.caption).foregroundStyle(Theme.muted)
                if let error { Text(error).font(.caption).foregroundStyle(Theme.danger) }
            }
            Spacer()
            Button { Task { await export() } } label: {
                if working { ProgressView() } else { Image(systemName: "square.and.arrow.up") }
            }
            .accessibilityLabel("Share \(file.name)")
        }
        .padding(12)
        .frame(maxWidth: 320)
        .background(RoundedRectangle(cornerRadius: 12).fill(Theme.raised))
        .sheet(item: Binding(get: { share.map(Exported.init) }, set: { if $0 == nil { share = nil; Platform.cleanExports() } })) { e in
            ActivityView(url: e.url)
        }
    }

    private func loadPreview() async {
        if let i = ImageCache.get(line.key) { image = i; return }
        let gen = ImageCache.generation
        do {
            let data = try await Core.shared.raw("file_preview", ["buffer": line.buffer.json, "id": .s(line.id ?? "")])
            // Off the main actor: downsampling a large image takes a moment.
            if let i = await Task.detached(priority: .userInitiated, operation: { decodePreview(data) }).value {
                if ImageCache.put(line.key, i, generation: gen) { image = i }
            } else {
                failed = true
            }
        } catch { failed = true }
    }

    /// Nothing is opened or run from the app: the share sheet hands the file to whatever the
    /// user picks (Save to Files, AirDrop, …). The temp copy is removed afterwards.
    private func export() async {
        working = true
        defer { working = false }
        do {
            let data = try await Core.shared.raw("fetch_file", ["buffer": line.buffer.json, "id": .s(line.id ?? "")])
            share = try Platform.exportFile(name: file.name, data: data)
        } catch { self.error = error.localizedDescription }
    }
}

private struct Exported: Identifiable {
    let url: URL
    var id: String { url.path }
}

struct ActivityView: UIViewControllerRepresentable {
    let url: URL
    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: [url], applicationActivities: nil)
    }
    func updateUIViewController(_ vc: UIActivityViewController, context: Context) {}
}

struct ImageViewer: View {
    let line: ChatLine
    @State private var share: URL?

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if let i = ImageCache.get(line.key) {
                Image(uiImage: i).resizable().scaledToFit()
            }
        }
        .navigationTitle(line.file?.name ?? "")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { CloseButton() }
            ToolbarItem(placement: .primaryAction) {
                Button {
                    Task {
                        if let d = try? await Core.shared.raw("fetch_file", ["buffer": line.buffer.json, "id": .s(line.id ?? "")]) {
                            share = try? Platform.exportFile(name: line.file?.name ?? "image", data: d)
                        }
                    }
                } label: { Image(systemName: "square.and.arrow.up") }
            }
        }
        .sheet(item: Binding(get: { share.map(Exported.init) }, set: { if $0 == nil { share = nil; Platform.cleanExports() } })) { e in
            ActivityView(url: e.url)
        }
    }
}

// MARK: - Thread

struct ThreadView: View {
    @Environment(AppModel.self) private var model
    let buffer: BufferRef
    let root: ChatLine
    @State private var lines: [ChatLine] = []
    @State private var composer = ComposerState()
    @State private var homeSheet: HomeSheet?
    @State private var chatSheet: ChatSheet?
    @State private var following: Bool?

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(lines.enumerated()), id: \.element.key) { i, l in
                        MessageRow(line: l, continued: false, inThread: true, actions: actions)
                        if i == 0 {
                            Text(lines.count > 1 ? "\(lines.count - 1) repl\(lines.count == 2 ? "y" : "ies")" : "No replies yet")
                                .font(.caption).foregroundStyle(Theme.muted)
                                .padding(.horizontal, 16).padding(.vertical, 8)
                            Divider()
                        }
                    }
                    // Bots at work in this thread (SPEC §8.13), at the bottom.
                    if let id = root.id {
                        ForEach(model.threadActivity(buffer, root: id), id: \.self) { t in
                            ActivityLine(text: t).padding(.horizontal, 16).padding(.vertical, 4)
                        }
                    }
                }
            }
            .defaultScrollAnchor(.bottom)
            Composer(buffer: buffer, threadRoot: root, state: composer, homeSheet: $homeSheet, chatSheet: $chatSheet)
        }
        .background(Theme.chat)
        .navigationTitle("Thread")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { CloseButton() }
            if let f = following {
                ToolbarItem(placement: .primaryAction) {
                    Button(f ? "Unfollow" : "Follow") {
                        Task {
                            let s: ThreadSummary? = try? await Core.shared.call(f ? "unfollow_thread" : "follow_thread",
                                                                                ["buffer": buffer.json, "msg": .s(root.id ?? "")])
                            following = s?.following ?? f
                        }
                    }
                }
            }
        }
        .task(id: model.threadVersion) { await load() }
    }

    private func load() async {
        guard let id = root.id else { return }
        lines = (try? await Core.shared.call("thread", ["buffer": buffer.json, "root": .s(id)])) ?? [root]
        if lines.isEmpty { lines = [root] }
        try? await Core.shared.run("mark_thread_read", ["buffer": buffer.json, "msg": .s(id)])
        if following == nil {
            let s: ThreadSummary? = try? await Core.shared.call("thread_summary", ["buffer": buffer.json, "msg": .s(id)])
            following = s?.following ?? false
        }
    }

    private var actions: MessageActions {
        MessageActions(
            reply: { _ in }, react: { l in chatSheet = .react(l) },
            quickReact: { l, e in Task { await model.react(l, emoji: e) } },
            edit: { l in composer.editing = l; composer.text = l.text },
            info: { l in chatSheet = .path(l) }, openThread: { _ in }, openImage: { _ in }, markUnread: { _ in })
    }
}

// MARK: - Reactions

struct ReactionPicker: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let line: ChatLine
    @State private var custom = ""
    private let more = ["👍", "🌊", "😂", "👀", "❤️", "🎉", "🙏", "😮", "😢", "🔥", "✅", "🌧️", "⛰️", "🌙", "🤝", "💯"]

    var body: some View {
        VStack(spacing: 16) {
            LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: 8), spacing: 12) {
                ForEach(more, id: \.self) { e in
                    Button(e) { pick(e) }.font(.title2)
                }
            }
            HStack {
                TextField("Any emoji", text: $custom).textFieldStyle(.roundedBorder)
                Button("React") { pick(custom) }.disabled(custom.isEmpty)
            }
        }
        .padding()
        .navigationTitle("React")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func pick(_ e: String) {
        let e = e.trimmingCharacters(in: .whitespaces)
        guard !e.isEmpty else { return }
        Task { await model.react(line, emoji: e) }
        dismiss()
    }
}

// MARK: - Message info (/why)

struct MessagePathView: View {
    let line: ChatLine
    @State private var path: MessagePathDTO?
    @State private var error: String?

    var body: some View {
        Form {
            if let p = path {
                Section("This message") {
                    LabeledContent("From", value: line.nick)
                    LabeledContent("Written", value: date(p.writtenMs))
                    if let s = p.sentMs { LabeledContent("Sent", value: date(s)) }
                    LabeledContent("State", value: p.state.rawValue)
                    if let f = p.failure { Text(f).foregroundStyle(Theme.danger) }
                }
                Section {
                    Text("Sealed end to end before it left the sender. \(Fmt.host(p.serverUrl)) stored an opaque blob under a rotating address and can't read it or tell who sent it.")
                        .font(.footnote)
                    LabeledContent("Server keeps it until", value: date(p.heldUntilMs))
                } header: { Text("What the server sees") }
                Section("Sealed for") {
                    Text("The people in \(line.buffer.isChannel ? "this channel" : line.buffer.isQuery ? "this conversation" : "here") at the time.")
                    DisclosureGroup("Who was that?") {
                        let who = p.sealedFor.who
                        if let n = who.names { Text(n) }
                        Text(who.how).font(.footnote).foregroundStyle(.secondary)
                    }
                }
                Section("ID") {
                    Text(p.id).font(.caption.monospaced()).textSelection(.enabled)
                }
            }
            if let error { Text(error).foregroundStyle(Theme.danger) }
        }
        .navigationTitle("Message info")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { ToolbarItem(placement: .cancellationAction) { CloseButton() } }
        .task {
            do { path = try await Core.shared.call("message_path", ["buffer": line.buffer.json, "id": .s(line.id ?? "")]) }
            catch { self.error = error.localizedDescription }
        }
    }

    private func date(_ ms: Int) -> String {
        Date(timeIntervalSince1970: Double(ms) / 1000).formatted(date: .abbreviated, time: .shortened)
    }
}

// MARK: - Channel / conversation details

struct BufferInfoView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let buffer: BufferRef
    @Binding var homeSheet: HomeSheet?
    @State private var members: [MemberDTO] = []
    @State private var topic = ""
    @State private var channel: ChannelDTO?
    @State private var inviteNick = ""
    @State private var networkMembers: [MemberDTO] = []
    @State private var error: String?
    @State private var confirmLeave = false

    private var info: BufferDTO? { model.buffers[buffer.id] }
    private var net: String { buffer.network ?? "" }

    var body: some View {
        Form {
            if buffer.isChannel {
                Section {
                    TextField("Topic", text: $topic, axis: .vertical)
                    if topic != (info?.topic ?? "") {
                        Button("Save topic") { run("set_topic", ["channel": buffer.json, "topic": .s(topic)]) }
                    }
                } header: { Text("Topic") } footer: { CommandHint(command: "/topic <text>") }
            }
            Section("Notifications") {
                Picker("Show as for you", selection: Binding(
                    get: { info?.notify ?? .all },
                    set: { l in run("set_notify", ["buffer": buffer.json, "level": .s(l.rawValue)]) })) {
                    Text("Everything new").tag(NotifyLevel.all)
                    Text("Only mentions and replies").tag(NotifyLevel.forYou)
                    Text("Quiet").tag(NotifyLevel.quiet)
                }
            }
            if let c = channel, buffer.isChannel {
                Section {
                    LabeledContent("Kind", value: c.closed ? "Secret" : c.inviteOnly ? "Invite-only" : "Open")
                    if c.canManage && !c.closed {
                        Toggle("Invite-only", isOn: Binding(get: { c.inviteOnly }, set: { v in
                            run("set_channel_invite_only", ["channel": buffer.json, "inviteOnly": .b(v)])
                        }))
                    }
                } footer: {
                    Text(c.closed ? "Not listed; only members know it exists. Members add people."
                         : c.canManage ? "Invite-only channels stay listed, but only members can add people."
                         : "Only the channel's creator or a network op can change this.")
                }
            }
            Section("Members (\(members.count))") {
                ForEach(members) { m in
                    NavigationLink { MemberView(networkId: net, nick: m.nick, select: { _ in dismiss() }) } label: { MemberRow(member: m) }
                }
            }
            if buffer.isChannel {
                let candidates = networkMembers.filter { nm in !members.contains { $0.id == nm.id } }
                if !candidates.isEmpty {
                    Section {
                        Picker("Add to channel", selection: $inviteNick) {
                            Text("Choose…").tag("")
                            ForEach(candidates) { m in Text(m.nick).tag(m.nick) }
                        }
                        if !inviteNick.isEmpty {
                            Button("Add \(inviteNick)") {
                                run("invite", ["channel": buffer.json, "nick": .s(inviteNick)])
                                inviteNick = ""
                            }
                        }
                    } footer: { CommandHint(command: "/invite <nick>") }
                }
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            Section {
                Button(buffer.isChannel ? "Leave channel" : "Close conversation", role: .destructive) { confirmLeave = true }
            }
        }
        .navigationTitle(info?.title ?? "")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { ToolbarItem(placement: .cancellationAction) { CloseButton() } }
        .onAppear { topic = info?.topic ?? "" }
        .task(id: model.membersVersion[buffer.id]) { await load() }
        .confirmationDialog(buffer.isChannel ? "Leave this channel?" : "Close this conversation?", isPresented: $confirmLeave, titleVisibility: .visible) {
            Button(buffer.isChannel ? "Leave" : "Close", role: .destructive) {
                Task {
                    do {
                        try await Core.shared.run("part", ["buffer": buffer.json, "reason": .null])
                        dismiss()
                    } catch { self.error = error.localizedDescription }
                }
            }
        } message: {
            Text(buffer.isChannel ? "Its history on this device is removed. You can rejoin an open channel; a secret one needs someone to add you." : "Its history on this device is removed.")
        }
    }

    private func load() async {
        members = (try? await Core.shared.call("names", ["buffer": buffer.json])) ?? []
        if buffer.isChannel {
            networkMembers = (try? await Core.shared.call("names", ["buffer": BufferRef.network(network: net).json])) ?? []
            let all: [ChannelDTO] = (try? await Core.shared.call("list_channels", ["network": .s(net)])) ?? []
            channel = all.first { $0.buffer == buffer }
        }
    }

    private func run(_ m: String, _ args: [String: J]) {
        Task {
            do {
                try await Core.shared.run(m, args)
                await load()
            } catch { self.error = error.localizedDescription }
        }
    }
}

// MARK: - Settings

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var changing = false
    @State private var erasing = false
    @State private var error: String?

    var body: some View {
        @Bindable var model = model
        Form {
            PictureSection(error: $error)
            Section {
                if model.biometricOffered {
                    Toggle("Unlock with Face ID", isOn: Binding(
                        get: { model.biometricReady },
                        set: { v in Task { do { try await model.setBiometric(v) } catch { self.error = error.localizedDescription } } }))
                } else {
                    LabeledContent("Face ID", value: "Unavailable")
                    Text(model.info?.biometricUnavailableReason ?? "Set up Face ID (and a device passcode) in iOS Settings to use it here.")
                        .font(.caption).foregroundStyle(Theme.muted)
                }
                Button("Change passcode") { changing = true }
                Button("Lock now") { Task { await model.lock() } }
            } header: { Text("Security") } footer: {
                Text("Everything on this iPhone is encrypted with your passcode. rainshadow locks whenever you leave it.")
            }
            Section {
                NavigationLink("Recovery key…") { RecoveryView() }
            } header: { Text("Recovery") } footer: {
                Text("A key shown once that takes your identity back if every device is lost, and keeps a stolen device from removing the others.")
            }
            NotificationsSection()
            Section {
                Picker("Check for messages", selection: Binding(get: { model.pollMs }, set: { v in Task { await model.setPollMs(v) } })) {
                    Text("Every second").tag(1000)
                    Text("Every 2 seconds").tag(2000)
                    Text("Every 5 seconds").tag(5000)
                    Text("Every 15 seconds").tag(15000)
                }
                Toggle("Developer mode", isOn: $model.devMode)
            } header: { Text("Advanced") } footer: {
                Text("rainshadow checks its mailboxes only while it's open. Developer mode shows IDs, epochs and mailboxes in Network details (never secrets).")
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            Section {
                Button("Erase everything on this iPhone…", role: .destructive) { erasing = true }
            } footer: {
                Text("Removes your identity, keys, networks and history from this device. It can't be undone.")
            }
            Section {
                LabeledContent("Version", value: model.info?.version ?? "")
                if let latest = model.latestRelease {
                    LabeledContent("Newest release", value: latest)
                }
                Toggle("Check for updates", isOn: $model.checkUpdates)
                Text("MLS with the X-Wing post-quantum ciphersuite, relayed through a server that stores only sealed blobs. Keys never leave this device.")
                    .font(.caption).foregroundStyle(Theme.muted)
            } header: { Text("About") } footer: {
                Text("Asks GitHub for the newest release every few hours while rainshadow is unlocked, to say when this app or a server you use is behind. Nothing about you goes with the request. Updates themselves come through TestFlight.")
            }
        }
        .navigationTitle("Settings")
        .navigationBarTitleDisplayMode(.inline)
        .sheet(isPresented: $changing) { NavigationStack { ChangePasscodeView() }.environment(model) }
        .sheet(isPresented: $erasing) { NavigationStack { EraseView() }.environment(model) }
    }
}

/// My picture (SPEC §8.14): one for every network.
private struct PictureSection: View {
    @Environment(AppModel.self) private var model
    @Binding var error: String?
    @State private var item: PhotosPickerItem?
    @State private var working = false

    var body: some View {
        Section {
            HStack(spacing: 14) {
                AvatarView(memberId: myId, avatar: model.myAvatar, size: 56)
                VStack(alignment: .leading, spacing: 8) {
                    PhotosPicker(selection: $item, matching: .images) {
                        Text("Change picture")
                    }
                    .disabled(working)
                    if model.myAvatar != nil {
                        Button("Remove picture", role: .destructive) { Task { await remove() } }
                            .disabled(working)
                    }
                }
                .buttonStyle(.borderless)
                Spacer()
                if working { ProgressView() }
            }
        } header: { Text("Picture") } footer: {
            Text("Shown beside your nick on every network.")
        }
        .task { await model.refreshMyAvatar() }
        .onChange(of: item) { _, i in
            guard let i else { return }
            item = nil
            Task { await set(i) }
        }
    }

    /// The disc's tint follows my member ID on the first network (each network has its own).
    private var myId: String? { model.networks.first?.myMember }

    private func set(_ i: PhotosPickerItem) async {
        working = true
        defer { working = false }
        error = nil
        guard let data = try? await i.loadTransferable(type: Data.self) else {
            error = "Couldn't read that photo."
            return
        }
        do { try await model.setAvatar(photo: data) } catch { self.error = error.localizedDescription }
    }

    private func remove() async {
        working = true
        defer { working = false }
        error = nil
        do { try await model.clearAvatar() } catch { self.error = error.localizedDescription }
    }
}

/// SPEC §8.9. Says plainly what each choice costs: who learns what, and what iOS keeps.
private struct NotificationsSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Section {
            if !model.pushAvailable {
                LabeledContent("Notifications", value: "Not in this build")
            } else {
                Toggle("Notifications", isOn: Binding(
                    get: { model.pushWanted },
                    set: { v in Task { await model.setPushWanted(v) } }))
                if model.pushWanted {
                    if !model.pushOn {
                        Text("Waiting for iOS to hand over a push token…")
                            .font(.caption).foregroundStyle(Theme.muted)
                    }
                    Picker("Notify me about", selection: Binding(
                        get: { model.pushLevel },
                        set: { v in Task { await model.setPushLevel(v) } })) {
                        Text("Mentions and direct messages").tag("direct")
                        Text("Every message").tag("all")
                    }
                    Picker("Lock screen shows", selection: Binding(
                        get: { model.pushTier },
                        set: { v in Task { await model.setPushTier(v) } })) {
                        Text("Only that something happened").tag("activity")
                        Text("Network, channel and who").tag("where")
                        Text("The message itself").tag("full")
                    }
                }
            }
        } header: { Text("Notifications") } footer: {
            Text(footer)
        }
    }

    private var footer: String {
        var s = "When someone writes, their app asks rainshadow's push relay to wake this iPhone. "
            + "The relay and Apple see when that happens, never what was said or where. Members of each "
            + "group can see that you have notifications on."
        if model.pushWanted && model.pushTier != "activity" {
            s += " Each message is its own notification, kept by iOS outside rainshadow's encryption."
                + " A preview shows only when a member of that conversation signed it."
        } else if model.pushWanted {
            s += " The lock screen holds one entry that counts the messages since you last opened the app."
        }
        return s
    }
}

private struct ChangePasscodeView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var old = ""
    @State private var new = ""
    @State private var again = ""
    @State private var error: String?
    @State private var busy = false

    var body: some View {
        Form {
            SecureField("Current passcode", text: $old).textContentType(.password)
            SecureField("New passcode", text: $new).textContentType(.newPassword)
            SecureField("New passcode again", text: $again).textContentType(.newPassword)
            if let error { Text(error).foregroundStyle(Theme.danger) }
            Button {
                Task {
                    busy = true
                    defer { busy = false }
                    do {
                        try await model.changePasscode(old: old, new: new)
                        dismiss()
                    } catch let e as CoreError {
                        error = e.kind == "wrong_passcode" ? "The current passcode isn't right." : e.message
                    } catch { self.error = error.localizedDescription }
                }
            } label: { if busy { ProgressView() } else { Text("Change passcode") } }
            .disabled(old.isEmpty || new.count < (model.info?.minPasscodeLen ?? 8) || new != again || busy)
        }
        .navigationTitle("Change passcode")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { ToolbarItem(placement: .cancellationAction) { CloseButton() } }
    }
}

private struct EraseView: View {
    @Environment(AppModel.self) private var model
    @State private var passcode = ""
    @State private var error: String?

    var body: some View {
        Form {
            Section {
                Text("This removes your identity and every network, channel and message from this iPhone. Other members keep their copies. There's no undo.")
                SecureField("Passcode", text: $passcode).textContentType(.password)
            }
            if let error { Text(error).foregroundStyle(Theme.danger) }
            Button("Erase everything", role: .destructive) {
                Task {
                    do {
                        try await model.eraseAll(passcode: passcode)
                        ImageCache.clear()
                    } catch let e as CoreError {
                        error = e.kind == "wrong_passcode" ? "That passcode isn't right." : e.message
                    } catch { self.error = error.localizedDescription }
                }
            }
            .disabled(passcode.isEmpty)
        }
        .navigationTitle("Erase")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { ToolbarItem(placement: .cancellationAction) { CloseButton() } }
    }
}
