import CoreImage.CIFilterBuiltins
import SwiftUI
import VisionKit

struct HomeSheetView: View {
    let sheet: HomeSheet
    let select: (BufferRef) -> Void
    let present: (HomeSheet) -> Void

    var body: some View {
        NavigationStack {
            Group {
                switch sheet {
                case .create(let link): CreateNetworkView(link: link)
                case .join(let link): JoinNetworkView(link: link)
                case .settings: SettingsView()
                case .network(let n): NetworkView(networkId: n, present: present, select: select)
                case .invite(let n): InviteView(networkId: n)
                case .deviceLink(let n): DeviceLinkView(networkId: n)
                case .newChannel(let n): NewChannelView(networkId: n, select: select)
                case .newQuery(let n): NewQueryView(networkId: n, select: select)
                case .directory(let n): DirectoryView(networkId: n, select: select)
                case .forYou: ForYouView(select: select)
                }
            }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    // The device link sheet brings its own Close: it asks first while the new
                    // device's history is still going out.
                    if !ownClose { CloseButton() }
                }
            }
        }
    }

    private var ownClose: Bool {
        if case .deviceLink = sheet { return true }
        return false
    }
}

struct CloseButton: View {
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        Button("Close") { dismiss() }
    }
}

/// "or type `/…`": every sheet names its slash command (GUI.md §4).
struct CommandHint: View {
    let command: String
    var body: some View {
        Text("or type `\(command)` in any conversation").font(.caption).foregroundStyle(Theme.muted)
    }
}

// MARK: - Links: paste or scan

/// A link field with Paste (no clipboard-access prompt: PasteButton) and Scan.
struct LinkField: View {
    let title: String
    @Binding var link: String
    @State private var scanning = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField(title, text: $link, axis: .vertical)
                .lineLimit(2...5)
                .font(.callout.monospaced())
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .accessibilityIdentifier("link-field")
            HStack {
                PasteButton(payloadType: String.self) { s in
                    if let first = s.first { link = first }
                }
                .buttonBorderShape(.capsule)
                .labelStyle(.titleAndIcon)
                if QRScanner.isAvailable {
                    Button { scanning = true } label: { Label("Scan QR", systemImage: "qrcode.viewfinder") }
                        .buttonStyle(.bordered)
                        .buttonBorderShape(.capsule)
                }
            }
        }
        .sheet(isPresented: $scanning) {
            QRScanner { code in
                link = code
                scanning = false
            }
            .ignoresSafeArea()
        }
    }
}

/// Scans `rainshadow://` QR codes with VisionKit (on-device; nothing is recorded).
struct QRScanner: UIViewControllerRepresentable {
    let found: (String) -> Void

    @MainActor static var isAvailable: Bool {
        DataScannerViewController.isSupported && DataScannerViewController.isAvailable
    }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let vc = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])],
                                           qualityLevel: .balanced, isHighlightingEnabled: true)
        vc.delegate = context.coordinator
        try? vc.startScanning()
        return vc
    }

    func updateUIViewController(_ vc: DataScannerViewController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(found: found) }

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let found: (String) -> Void
        private var done = false
        init(found: @escaping (String) -> Void) { self.found = found }

        func dataScanner(_ scanner: DataScannerViewController, didAdd items: [RecognizedItem], allItems: [RecognizedItem]) {
            for case .barcode(let b) in items {
                // Only our own links; anything else (URLs, Wi-Fi codes) is ignored.
                if let s = b.payloadStringValue, s.hasPrefix("rainshadow://"), !done {
                    done = true
                    scanner.stopScanning()
                    found(s)
                }
            }
        }
    }
}

enum QR {
    static func image(_ text: String) -> UIImage? {
        let f = CIFilter.qrCodeGenerator()
        f.message = Data(text.utf8)
        f.correctionLevel = "M"
        guard let out = f.outputImage?.transformed(by: CGAffineTransform(scaleX: 10, y: 10)),
              let cg = CIContext().createCGImage(out, from: out.extent) else { return nil }
        return UIImage(cgImage: cg)
    }
}

// MARK: - Create / join

struct CreateNetworkView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State var link: String
    @State private var name = ""
    @State private var nick = ""
    @State private var error: String?
    @State private var busy = false

    var body: some View {
        Form {
            Section {
                LinkField(title: "rainshadow://…/create?…", link: $link)
            } header: {
                Text("Creation link")
            } footer: {
                Text("The server's owner makes single-use creation links (`rainshadow-server ticket`). It names the server; there is nothing else to set up.")
            }
            Section("Network") {
                TextField("Network name", text: $name).autocorrectionDisabled().accessibilityIdentifier("network-name")
                TextField("Your nick", text: $nick)
                    .textInputAutocapitalization(.never).autocorrectionDisabled().accessibilityIdentifier("nick")
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            Section {
                Button {
                    Task { await create() }
                } label: {
                    if busy { ProgressView() } else { Text("Create network") }
                }
                .disabled(link.isEmpty || name.isEmpty || nick.isEmpty || busy)
                .accessibilityIdentifier("create-network")
            } footer: {
                CommandHint(command: "/network create <link> <name> <nick>")
            }
        }
        .navigationTitle("Create a network")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func create() async {
        busy = true
        defer { busy = false }
        do {
            let _: String = try await Core.shared.call("create_network", ["link": .s(link), "name": .s(name), "nick": .s(nick)])
            await model.reloadAll()
            dismiss()
        } catch let e as CoreError {
            error = e.kind == "transport" ? "\(e.message)\nIf the link was used or expired, ask the server's owner for a new one." : e.message
        } catch { self.error = error.localizedDescription }
    }
}

struct JoinNetworkView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State var link: String
    @State private var nick = ""
    @State private var error: String?
    @State private var busy = false

    /// A device link (SPEC §3.2): this phone becomes another device of someone already on
    /// the network, so there's no nick to pick.
    private var isDeviceLink: Bool { link.contains("/device?") }

    var body: some View {
        Form {
            Section {
                LinkField(title: "rainshadow://…", link: $link)
            } header: {
                Text(isDeviceLink ? "Device link" : "Invite link")
            } footer: {
                if isDeviceLink {
                    Text("From /device link on your other device. This phone joins as you, with your nick, channels and the last week of history, once that device is online; your other networks follow.")
                } else {
                    Text("Single-use. Your inviter's app admits you when it's online; you'll see their fingerprint while you wait. Compare it with them.")
                }
            }
            if !isDeviceLink {
                Section("You") {
                    TextField("Your nick", text: $nick)
                        .textInputAutocapitalization(.never).autocorrectionDisabled().accessibilityIdentifier("nick")
                }
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            Section {
                Button {
                    Task { await join() }
                } label: {
                    if busy { ProgressView() } else { Text(isDeviceLink ? "Add this device" : "Join") }
                }
                .disabled(link.isEmpty || (nick.isEmpty && !isDeviceLink) || busy)
                .accessibilityIdentifier("join-network")
            } footer: {
                CommandHint(command: "/network join <link> <nick>")
            }
        }
        .navigationTitle("Join a network")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func join() async {
        busy = true
        defer { busy = false }
        do {
            if isDeviceLink {
                try await Core.shared.run("add_device", ["link": .s(link)])
            } else {
                try await Core.shared.run("join_network", ["link": .s(link), "nick": .s(nick)])
            }
            await model.refreshPendingJoins()
            dismiss()
        } catch { self.error = error.localizedDescription }
    }
}

// MARK: - Invite

struct InviteView: View {
    @Environment(AppModel.self) private var model
    let networkId: String
    @State private var note = ""
    @State private var link: String?
    @State private var error: String?
    @State private var invites: [InviteDTO] = []
    @State private var copied = false
    @State private var sharing = false

    var body: some View {
        Form {
            if let link {
                Section {
                    if let img = QR.image(link) {
                        Image(uiImage: img).interpolation(.none).resizable().scaledToFit()
                            .frame(maxWidth: 260).padding(12)
                            .background(Color.white).clipShape(RoundedRectangle(cornerRadius: 12))
                            .frame(maxWidth: .infinity)
                            .accessibilityLabel("Invite QR code")
                    }
                    Button {
                        Platform.copySecret(link)
                        copied = true
                    } label: {
                        Label(copied ? "Copied (clears in 2 minutes)" : "Copy invite link", systemImage: copied ? "checkmark" : "doc.on.doc")
                    }
                    Button { sharing = true } label: { Label("Share…", systemImage: "square.and.arrow.up") }
                    // Not selectable: copying goes through the button above (this device
                    // only, cleared after two minutes), never the system Copy menu.
                    Text(link).font(.caption2.monospaced()).foregroundStyle(Theme.muted)
                        .accessibilityIdentifier("invite-link")
                } footer: {
                    Text("Single-use, valid 7 days. Best: let them scan the code in person. Keep rainshadow open (in front) until they're in: your app admits them.")
                }
                if let n = model.network(networkId) {
                    Section("They should see this fingerprint when joining") {
                        Text(Fmt.fingerprint(n.myFingerprint)).font(.callout.monospaced())
                    }
                }
            } else {
                Section {
                    TextField("Who is it for? (only you see this)", text: $note)
                    Button("Make invite") { Task { await make() } }.accessibilityIdentifier("make-invite")
                } footer: {
                    CommandHint(command: "/network invite")
                }
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            if !invites.isEmpty {
                Section("Invites you made") {
                    ForEach(invites) { i in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(i.note ?? "Invite \(i.id.prefix(6))")
                                Text(i.used ? "used" : "open · \(Fmt.ago(ms: i.createdMs))").font(.caption).foregroundStyle(Theme.muted)
                            }
                            Spacer()
                            if !i.used {
                                Button("Revoke", role: .destructive) {
                                    Task {
                                        try? await Core.shared.run("revoke_invite", ["network": .s(networkId), "id": .s(i.id)])
                                        await loadInvites()
                                    }
                                }
                                .buttonStyle(.borderless)
                            }
                        }
                    }
                }
            }
        }
        .navigationTitle("Invite someone")
        .navigationBarTitleDisplayMode(.inline)
        .task { await loadInvites() }
        .sheet(isPresented: $sharing) {
            if let link { SecretShareSheet(text: link) }
        }
    }

    private func make() async {
        do {
            link = try await Core.shared.call("create_invite", ["network": .s(networkId), "note": .opt(note.isEmpty ? nil : note)])
            await loadInvites()
        } catch { self.error = error.localizedDescription }
    }

    private func loadInvites() async {
        invites = (try? await Core.shared.call("invites", ["network": .s(networkId)])) ?? []
    }
}

// MARK: - Device link

/// `/device link`: add another of my devices (SPEC §3.2). The link is made when the sheet
/// opens and shown as a QR code, for another phone or tablet to scan in Join a network; a
/// computer takes the copied link in `/device add`.
///
/// Once the new device is in, the sheet follows the history going out to it (one upload per
/// network the link replicates to, SPEC §8.10) and asks before closing while any is still on
/// its way: this app locks and stops the core when it leaves the foreground, so leaving
/// early strands the new device (issue #1).
struct DeviceLinkView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let networkId: String
    @State private var link: String?
    @State private var error: String?
    @State private var copied = false
    /// Fingerprints I had when the link was made; nil until the first list arrives.
    @State private var before: Set<String>?
    @State private var arrived: DeviceDTO?
    @State private var confirmClose = false
    /// Transfers already there when this sheet opened: not this link's.
    @State private var transfersBefore: Set<String> = []

    private var transfers: [HistoryTransferDTO] { model.historyTransfers.filter { !transfersBefore.contains($0.id) } }
    private var sending: [HistoryTransferDTO] { transfers.filter(\.open) }
    private var failed: [HistoryTransferDTO] { transfers.filter { $0.state == "failed" } }
    private var netsDone: Int { Set(transfers.filter { $0.state == "done" }.map(\.network)).count }
    private var netsTotal: Int { model.networks.count }
    /// In, but still waiting on this device. Right after it arrives the first transfer may
    /// not have been reported yet: that counts as owed too, so "done" never flashes.
    private var owed: Bool { arrived != nil && (!sending.isEmpty || transfers.isEmpty) }

    var body: some View {
        Form {
            if let arrived {
                Section {
                    Label("\(arrived.name) is in", systemImage: owed ? "arrow.up.circle" : "checkmark.circle.fill")
                        .foregroundStyle(owed ? Theme.accent : Theme.sage)
                        .accessibilityIdentifier("device-arrived")
                    if owed {
                        HStack(alignment: .top, spacing: 10) {
                            ProgressView()
                            Text("Sending it your channels, direct messages and the last 7 days of history\(netsTotal > 1 ? ", network by network (\(netsDone) of \(netsTotal) done)" : "")…")
                        }
                        .accessibilityIdentifier("device-history-sending")
                        Text("Keep rainshadow in front until this says it's done: leaving locks the app and stops the upload.")
                            .font(.footnote).foregroundStyle(Theme.muted)
                    } else if let f = failed.first {
                        Text("History for \(failed.map { netName($0.network) }.joined(separator: ", ")) couldn't be sent: \(f.error ?? "unknown error"). It can ask again there with /device history.")
                            .foregroundStyle(Theme.danger)
                            .accessibilityIdentifier("device-history-failed")
                    } else {
                        Text("It has your channels, direct messages and the last 7 days of history\(netsTotal > 1 ? " on \(netsDone == netsTotal ? "every network" : "\(netsDone) of \(netsTotal) networks")" : ""). You can close this.")
                            .accessibilityIdentifier("device-history-done")
                    }
                    if netsTotal > 1 {
                        ForEach(transfers) { t in
                            HStack {
                                Text(netName(t.network))
                                Spacer()
                                Text(stateText(t)).foregroundStyle(t.state == "failed" ? Theme.danger : Theme.muted)
                            }
                            .font(.callout)
                        }
                    }
                }
            } else if let link {
                Section {
                    if let img = QR.image(link) {
                        Image(uiImage: img).interpolation(.none).resizable().scaledToFit()
                            .frame(maxWidth: 260).padding(12)
                            .background(Color.white).clipShape(RoundedRectangle(cornerRadius: 12))
                            .frame(maxWidth: .infinity)
                            .accessibilityLabel("Device link QR code")
                    }
                    Button {
                        Platform.copySecret(link)
                        copied = true
                    } label: {
                        Label(copied ? "Copied (clears in 2 minutes)" : "Copy device link", systemImage: copied ? "checkmark" : "doc.on.doc")
                    }
                    .accessibilityIdentifier("copy-device-link")
                } footer: {
                    Text("Single use, 30 minutes. On another phone: Join a network, then Scan QR. On a computer: /device add <link>. Whoever scans or pastes it becomes you, on every network you're on, so keep it between your own devices. Keep rainshadow open (in front) until the new device is in and this sheet says its history has been sent.")
                }
                if let n = model.network(networkId) {
                    Section("The new device should show this fingerprint") {
                        Text(Fmt.fingerprint(n.myFingerprint)).font(.callout.monospaced())
                    }
                }
            } else if error == nil {
                Section { ProgressView() }
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
        }
        .navigationTitle("Add another device")
        .navigationBarTitleDisplayMode(.inline)
        .interactiveDismissDisabled(owed)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Close") {
                    if owed { confirmClose = true } else { dismiss() }
                }
                .accessibilityIdentifier("device-link-close")
            }
        }
        .confirmationDialog("History is still being sent", isPresented: $confirmClose, titleVisibility: .visible) {
            Button("Close anyway", role: .destructive) { dismiss() }
            Button("Keep open", role: .cancel) {}
        } message: {
            Text("If you leave now, \(arrived?.name ?? "the new device") gets the rest the next time both devices are online. Staying here a little longer finishes it.")
        }
        .task { await make() }
        .task { await watch() }
    }

    private func make() async {
        guard link == nil else { return }
        do {
            link = try await Core.shared.call("create_device_link", ["network": .s(networkId)])
        } catch { self.error = error.localizedDescription }
    }

    /// Watch my device list for the new one (every 2 s, like the desktop sheet). The core
    /// admits it on its own; this only notices.
    private func watch() async {
        transfersBefore = Set(model.historyTransfers.map(\.id))
        while !Task.isCancelled {
            if let ds: [DeviceDTO] = try? await Core.shared.call("devices", ["network": .s(networkId)]) {
                if before == nil {
                    before = Set(ds.map(\.fingerprint))
                } else if arrived == nil, let b = before {
                    arrived = ds.first { !$0.thisDevice && !b.contains($0.fingerprint) }
                }
                if let a = arrived {
                    // its name can follow a moment after the device itself
                    arrived = ds.first { $0.fingerprint == a.fingerprint } ?? a
                    link = nil
                }
            }
            try? await Task.sleep(for: .seconds(2))
        }
    }

    private func netName(_ id: String) -> String { model.network(id)?.name ?? "a network" }

    private func stateText(_ t: HistoryTransferDTO) -> String {
        switch t.state {
        case "expected": return "waiting for it to ask"
        case "pending": return t.error.map { "retrying (\($0))" } ?? "about to send"
        case "uploading": return "sending…"
        case "done": return "sent"
        default: return "couldn't send: \(t.error ?? "unknown error")"
        }
    }
}

// MARK: - Channels and people

struct NewChannelView: View {
    @Environment(AppModel.self) private var model
    let networkId: String
    let select: (BufferRef) -> Void
    @State private var name = ""
    @State private var secret = false
    @State private var error: String?

    var body: some View {
        Form {
            Section {
                HStack(spacing: 2) {
                    Text(secret ? "🔒" : "#").foregroundStyle(Theme.muted)
                    TextField("channel", text: $name).textInputAutocapitalization(.never).autocorrectionDisabled()
                        .accessibilityIdentifier("channel-name")
                        // Channel names have no spaces: typing one gives a dash.
                        .onChange(of: name) { _, n in
                            let d = n.replacingOccurrences(of: #"\s"#, with: "-", options: .regularExpression)
                            if d != n { name = d }
                        }
                }
            }
            Section {
                Picker("Kind", selection: $secret) {
                    Text("Open").tag(false)
                    Text("Secret").tag(true)
                }
                .pickerStyle(.segmented)
            } footer: {
                Text(secret
                     ? "Never listed; its name is hidden from everyone outside it. Members add people."
                     : "Listed in the directory; anyone on the network can join.")
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            Section {
                Button(secret ? "Create secret channel" : "Create or join") { Task { await go() } }
                    .disabled(cleanName.count < 2)
                    .accessibilityIdentifier("create-channel")
            } footer: {
                CommandHint(command: secret ? "/join \(cleanName) secret" : "/join \(cleanName)")
            }
        }
        .navigationTitle("New channel")
        .navigationBarTitleDisplayMode(.inline)
    }

    private var cleanName: String {
        let n = name.trimmingCharacters(in: .whitespaces)
        return n.hasPrefix("#") ? n : "#" + n
    }

    private func go() async {
        do {
            select(try await model.joinOrCreate(network: networkId, name: cleanName, secret: secret))
        } catch { self.error = error.localizedDescription }
    }
}

struct NewQueryView: View {
    let networkId: String
    let select: (BufferRef) -> Void
    @State private var members: [MemberDTO] = []
    @State private var error: String?

    var body: some View {
        List {
            if let error { Text(error).foregroundStyle(Theme.danger) }
            ForEach(members.filter { !$0.isMe }) { m in
                Button {
                    Task {
                        do {
                            select(try await Core.shared.call("open_query", ["network": .s(networkId), "nick": .s(m.nick)]))
                        } catch { self.error = error.localizedDescription }
                    }
                } label: {
                    MemberRow(member: m)
                }
            }
            if members.count <= 1 {
                Text("Nobody else is on this network yet. Invite someone first.").foregroundStyle(Theme.muted)
            }
        }
        .navigationTitle("Message someone")
        .navigationBarTitleDisplayMode(.inline)
        .task {
            members = (try? await Core.shared.call("names", ["buffer": BufferRef.network(network: networkId).json])) ?? []
        }
    }
}

struct DirectoryView: View {
    @Environment(AppModel.self) private var model
    let networkId: String
    let select: (BufferRef) -> Void
    @State private var channels: [ChannelDTO] = []
    @State private var error: String?

    var body: some View {
        List {
            if let error { Text(error).foregroundStyle(Theme.danger) }
            ForEach(channels) { c in
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 4) {
                            if c.closed { Image(systemName: "lock.fill").font(.caption) }
                            Text(c.display).font(.body.weight(.medium))
                            if c.inviteOnly { Text("invite-only").font(.caption2).foregroundStyle(Theme.muted) }
                        }
                        if !c.topic.isEmpty { Text(c.topic).font(.caption).foregroundStyle(Theme.dim).lineLimit(2) }
                        HStack(spacing: 6) {
                            if let n = c.memberCount { Text("\(n) member\(n == 1 ? "" : "s")") }
                            if let g = c.group { Text("· \(g)") }
                        }
                        .font(.caption2).foregroundStyle(Theme.muted)
                    }
                    Spacer()
                    if c.joined, let b = c.buffer {
                        Button("Open") { select(b) }.buttonStyle(.bordered)
                    } else if c.inviteOnly {
                        EmptyView()
                    } else {
                        Button("Join") {
                            Task {
                                do {
                                    select(try await Core.shared.call("join_channel", ["network": .s(networkId), "name": .s(c.name)]))
                                } catch { self.error = error.localizedDescription }
                            }
                        }
                        .buttonStyle(.borderedProminent)
                    }
                }
            }
            if channels.isEmpty { Text("No channels yet.").foregroundStyle(Theme.muted) }
        }
        .navigationTitle("Channels")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: model.directoryVersion[networkId]) {
            do { channels = try await Core.shared.call("list_channels", ["network": .s(networkId)]) }
            catch { self.error = error.localizedDescription }
        }
    }
}

struct MemberRow: View {
    let member: MemberDTO

    var body: some View {
        HStack {
            Text(member.op ? "@" : " ").font(.body.monospaced()).foregroundStyle(Theme.accent)
            Text(member.nick).foregroundStyle(Theme.nick(member.nick)).fontWeight(member.isMe ? .semibold : .regular)
            if member.isMe { Text("you").font(.caption).foregroundStyle(Theme.muted) }
            Spacer()
            switch member.compared {
            case .yes: Image(systemName: "checkmark.seal").foregroundStyle(Theme.sage).accessibilityLabel("fingerprint compared")
            case .keyChanged: Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.danger).accessibilityLabel("key changed")
            case .never: EmptyView()
            }
        }
    }
}

// MARK: - Network

struct NetworkView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let networkId: String
    let present: (HomeSheet) -> Void
    let select: (BufferRef) -> Void
    @State private var members: [MemberDTO] = []
    @State private var nick = ""
    @State private var confirmLeave = false
    @State private var error: String?
    @State private var dev: DevNetworkDTO?

    var body: some View {
        if let n = model.network(networkId) {
            Form {
                Section("Network") {
                    LabeledContent("Name", value: n.name)
                    LabeledContent("Server", value: Fmt.host(n.serverUrl))
                    LabeledContent("Server version", value: model.serverVersion(n.serverUrl) ?? "not known yet")
                    if let latest = model.serverUpdate(n.serverUrl) {
                        Label("rainshadow \(latest) is out. Whoever runs \(Fmt.host(n.serverUrl)) can update it; until then everything keeps working.", systemImage: "info.circle")
                            .font(.caption).foregroundStyle(Theme.accent)
                    }
                    if !n.serverUrl.hasPrefix("https://") {
                        Label("This server isn't using TLS. Messages are still end-to-end encrypted, but your network can see when you talk to it.", systemImage: "exclamationmark.triangle")
                            .font(.caption).foregroundStyle(Theme.rain)
                    }
                    LabeledContent("Members", value: "\(n.memberCount)")
                }
                Section {
                    HStack {
                        TextField("Nick", text: $nick).textInputAutocapitalization(.never).autocorrectionDisabled()
                        if nick != n.myNick && !nick.isEmpty {
                            Button("Save") {
                                Task {
                                    do { try await Core.shared.run("set_nick", ["network": .s(networkId), "nick": .s(nick)]) }
                                    catch { self.error = error.localizedDescription }
                                }
                            }
                        }
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Your fingerprint").font(.caption).foregroundStyle(Theme.muted)
                        Text(Fmt.fingerprint(n.myFingerprint)).font(.callout.monospaced()).textSelection(.enabled)
                    }
                } header: { Text("You") } footer: {
                    Text("Read it aloud with someone to check nobody is in the middle. They compare it with what their app shows for you.")
                }
                Section {
                    if n.iAmOp {
                        Button { present(.invite(networkId)) } label: { Label("Invite someone", systemImage: "qrcode") }
                    }
                    Button { present(.directory(networkId)) } label: { Label("Browse channels", systemImage: "list.bullet") }
                    Button { present(.newChannel(networkId)) } label: { Label("New channel", systemImage: "number") }
                }
                Section("People") {
                    ForEach(members) { m in
                        NavigationLink { MemberView(networkId: networkId, nick: m.nick, select: select) } label: { MemberRow(member: m) }
                    }
                }
                if model.devMode, let dev {
                    DevSection(dev: dev)
                }
                if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
                Section {
                    Button("Leave \(n.name)", role: .destructive) { confirmLeave = true }
                } footer: {
                    CommandHint(command: "/network leave")
                }
            }
            .navigationTitle(n.name)
            .navigationBarTitleDisplayMode(.inline)
            .onAppear { nick = n.myNick }
            .task(id: model.membersVersion["net:\(networkId)"]) {
                members = (try? await Core.shared.call("names", ["buffer": BufferRef.network(network: networkId).json])) ?? []
                if model.devMode { dev = try? await Core.shared.call("dev_info", ["network": .s(networkId)]) }
            }
            .confirmationDialog("Leave \(n.name)?", isPresented: $confirmLeave, titleVisibility: .visible) {
                Button("Leave network", role: .destructive) {
                    Task {
                        do {
                            try await Core.shared.run("leave_network", ["network": .s(networkId)])
                            dismiss()
                        } catch { self.error = error.localizedDescription }
                    }
                }
            } message: {
                Text("You leave every channel and conversation in it. Getting back in needs a new invite.")
            }
        } else {
            Text("You're no longer on this network.").foregroundStyle(Theme.muted)
        }
    }
}

struct DevSection: View {
    let dev: DevNetworkDTO
    var body: some View {
        Section("Developer (no secrets)") {
            row("network id", dev.networkId)
            row("server network", dev.serverNetwork)
            row("generation / epoch", "\(dev.generation) / \(dev.epoch)")
            row("write key id", "\(dev.writeKeyId)\(dev.keyRegistered ? "" : " (unregistered)")")
            row("network mailbox", dev.networkMailbox.stored)
            ForEach(dev.groups, id: \.groupId) { g in
                row("\(g.title) · \(g.kind)", "epoch \(g.epoch) · \(g.members) members\n\(g.groupId)")
            }
        }
    }

    private func row(_ k: String, _ v: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(k).font(.caption2).foregroundStyle(Theme.muted)
            Text(v).font(.caption.monospaced()).textSelection(.enabled)
        }
    }
}

// MARK: - A person

struct MemberView: View {
    @Environment(AppModel.self) private var model
    let networkId: String
    let nick: String
    let select: (BufferRef) -> Void
    @State private var member: MemberDTO?
    @State private var error: String?
    @State private var confirmKick = false
    @State private var reason = ""

    var body: some View {
        Form {
            if let m = member {
                Section {
                    HStack {
                        Text(m.nick).font(.title2.weight(.semibold)).foregroundStyle(Theme.nick(m.nick))
                        if m.op { Text("op").font(.caption).padding(4).background(Capsule().fill(Theme.raised)) }
                    }
                }
                Section {
                    Text(Fmt.fingerprint(m.fingerprint)).font(.body.monospaced()).textSelection(.enabled)
                    switch m.compared {
                    case .never:
                        Button { Task { await mark(true) } } label: { Label("We compared it: it matches", systemImage: "checkmark.seal") }
                    case .yes(let at):
                        Label("You compared it \(Fmt.ago(ms: at))", systemImage: "checkmark.seal.fill").foregroundStyle(Theme.sage)
                        Button("Forget that we compared") { Task { await mark(false) } }
                    case .keyChanged(let at):
                        Label("Their key changed since you compared it \(Fmt.ago(ms: at)). Compare again.", systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(Theme.danger)
                        Button { Task { await mark(true) } } label: { Label("We compared the new one", systemImage: "checkmark.seal") }
                    }
                } header: { Text("Fingerprint") } footer: {
                    Text("Compare it with \(m.nick) in person or on a call. Marking it is only for you; nobody is told.")
                }
                if !m.isMe {
                    Section {
                        Button { Task { await openQuery() } } label: { Label("Message \(m.nick)", systemImage: "bubble.left") }
                    }
                    if model.network(networkId)?.iAmOp == true {
                        Section("Op") {
                            Button(m.op ? "Remove op" : "Make op") {
                                Task {
                                    do {
                                        try await Core.shared.run("set_op", ["network": .s(networkId), "nick": .s(m.nick), "grant": .b(!m.op)])
                                        await load()
                                    } catch { self.error = error.localizedDescription }
                                }
                            }
                            Button("Remove from network…", role: .destructive) { confirmKick = true }
                        }
                    }
                }
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
        }
        .navigationTitle(nick)
        .navigationBarTitleDisplayMode(.inline)
        .task { await load() }
        .alert("Remove \(nick) from the network?", isPresented: $confirmKick) {
            TextField("Reason (optional)", text: $reason)
            Button("Remove", role: .destructive) {
                Task {
                    do {
                        try await Core.shared.run("kick_from_network", ["network": .s(networkId), "nick": .s(nick), "reason": .opt(reason.isEmpty ? nil : reason)])
                    } catch { self.error = error.localizedDescription }
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("They're taken out of every channel and conversation, and the network's keys change so they can't read on.")
        }
    }

    private func load() async {
        do { member = try await Core.shared.call("whois", ["network": .s(networkId), "nick": .s(nick)]) }
        catch { self.error = error.localizedDescription }
    }

    private func mark(_ on: Bool) async {
        do {
            if on {
                member = try await Core.shared.call("mark_compared", ["network": .s(networkId), "nick": .s(nick)])
            } else {
                try await Core.shared.run("unmark_compared", ["network": .s(networkId), "nick": .s(nick)])
                await load()
            }
        } catch { self.error = error.localizedDescription }
    }

    private func openQuery() async {
        do { select(try await Core.shared.call("open_query", ["network": .s(networkId), "nick": .s(nick)])) }
        catch { self.error = error.localizedDescription }
    }
}

// MARK: - For you

struct ForYouView: View {
    @Environment(AppModel.self) private var model
    let select: (BufferRef) -> Void
    @State private var items: [ForYouItem] = []

    var body: some View {
        List {
            ForEach(items, id: \.line.key) { item in
                Button { select(item.line.buffer) } label: {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text(model.buffers[item.line.buffer.id]?.title ?? "").font(.caption.weight(.semibold))
                            Text(item.reason.label).font(.caption).foregroundStyle(Theme.accent)
                            Spacer()
                            Text(Fmt.time(item.line.date)).font(.caption2).foregroundStyle(Theme.muted)
                        }
                        (Text(item.line.nick).foregroundStyle(Theme.nick(item.line.nick)) + Text("  ") + Text(item.line.text).foregroundStyle(Theme.fg))
                            .font(.subheadline).lineLimit(3)
                    }
                }
            }
            if items.isEmpty { Text("Nothing new for you.").foregroundStyle(Theme.muted) }
        }
        .navigationTitle("For you")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button("Mark all read") {
                    Task {
                        try? await Core.shared.run("mark_all_read", ["network": .null])
                        items = []
                    }
                }
            }
        }
        .task {
            let c: CatchUpDTO? = try? await Core.shared.call("catch_up", ["limit": .i(20)])
            items = c?.forYou ?? []
        }
    }
}

/// The share sheet for a secret (an invite link): sending it in a message or by AirDrop is
/// fine, but its own "Copy" would bypass the local-only, expiring copy.
struct SecretShareSheet: UIViewControllerRepresentable {
    let text: String
    func makeUIViewController(context: Context) -> UIActivityViewController {
        let vc = UIActivityViewController(activityItems: [text], applicationActivities: nil)
        vc.excludedActivityTypes = [.copyToPasteboard, .addToReadingList, .saveToCameraRoll, .print, .assignToContact]
        return vc
    }
    func updateUIViewController(_ vc: UIActivityViewController, context: Context) {}
}
