import SwiftUI

/// What a sheet on the home screen shows.
enum HomeSheet: Identifiable, Hashable {
    case create(link: String = "")
    case join(link: String = "")
    case settings
    case network(String)
    case invite(String)
    /// `details`: opened from the banner, to look at the link that's running (or finished),
    /// never to make a new one.
    case deviceLink(String, details: Bool = false)
    case newChannel(String)
    case newQuery(String)
    case directory(String)
    case forYou
    /// Account recovery (SPEC §3.3).
    case recovery
    case recoveryKey(String, rotated: Bool)
    case recoveryLink(String, nick: String)
    case removeDevice(String, target: String)

    var id: String {
        switch self {
        case .create: return "create"
        case .join: return "join"
        case .settings: return "settings"
        case .network(let n): return "network:\(n)"
        case .invite(let n): return "invite:\(n)"
        case .deviceLink(let n, _): return "deviceLink:\(n)"
        case .newChannel(let n): return "newChannel:\(n)"
        case .newQuery(let n): return "newQuery:\(n)"
        case .directory(let n): return "directory:\(n)"
        case .forYou: return "forYou"
        case .recovery: return "recovery"
        case .recoveryKey: return "recoveryKey"
        case .recoveryLink(let n, let nick): return "recoveryLink:\(n):\(nick)"
        case .removeDevice(let n, let t): return "removeDevice:\(n):\(t)"
        }
    }
}

struct HomeView: View {
    @Environment(AppModel.self) private var model
    @State private var selection: String?
    @State private var sheet: HomeSheet?
    @State private var columns: NavigationSplitViewVisibility = .all
    /// Dragging networks, sections and channels into my own order (SPEC §8.10).
    @State private var arranging = false

    var body: some View {
        NavigationSplitView(columnVisibility: $columns) {
            Group { if arranging { arrangeList } else { sidebar } }
                .navigationTitle("rainshadow")
                .toolbar { toolbar }
        } detail: {
            if let key = selection, let b = model.buffers[key]?.id {
                ChatView(buffer: b, sheet: $sheet).id(key)
            } else {
                EmptyDetail()
            }
        }
        .tint(Theme.accent)
        .sheet(item: $sheet) { s in
            HomeSheetView(sheet: s, select: { selection = $0.id; sheet = nil }, present: { sheet = $0 })
                .environment(model)
        }
        .onChange(of: model.buffers.keys.count) { _, _ in
            if let key = selection, model.buffers[key] == nil { selection = nil }
        }
        .onChange(of: selection) { _, key in model.visibleBuffer = key.flatMap { model.buffers[$0]?.id } }
        // SPEC §3.3: the first network without a recovery key offers to set one up, once
        // nothing else is on screen; the sheet has "Don't ask again".
        .onChange(of: model.recoverySuggested) { _, now in
            if now, sheet == nil {
                model.recoverySuggested = false
                sheet = .recovery
            }
        }
        .overlay(alignment: .bottom) { ToastView() }
    }

    private var sidebar: some View {
        List(selection: $selection) {
            if !model.offline.isEmpty {
                OfflineBanner().listRowBackground(Color.clear)
            }
            if let u = model.update {
                UpdateBanner(update: u).listRowBackground(Color.clear)
            }
            if let dl = model.deviceLink {
                DeviceLinkBanner(link: dl) { sheet = .deviceLink(dl.network, details: true) }.listRowBackground(Color.clear)
            }
            if !model.pendingJoins.isEmpty {
                Section("Waiting to be let in") {
                    ForEach(model.pendingJoins) { j in PendingJoinRow(join: j) }
                }
            }
            if model.forYouTotal > 0 {
                Button { sheet = .forYou } label: {
                    HStack {
                        Label("For you", systemImage: "sparkles").foregroundStyle(Theme.accent)
                        Spacer()
                        Badge(count: model.forYouTotal, strong: true)
                    }
                }
            }
            if model.networks.isEmpty {
                WelcomeCard(sheet: $sheet).listRowBackground(Color.clear).listRowInsets(EdgeInsets())
            }
            ForEach(model.networks) { n in
                Section {
                    // The network's own buffer first (as on the desktop): notices and commands.
                    if let b = model.networkBuffer(of: n.id) {
                        BufferRow(buffer: b).tag(b.id.id).accessibilityIdentifier("network-buffer")
                    }
                    ForEach(model.sidebarItems(of: n.id)) { item in
                        switch item {
                        case .section(let net, let name): SectionHeaderRow(network: net, name: name)
                        case .channel(let b): ChannelRow(buffer: b).tag(b.id.id)
                        }
                    }
                    ForEach(model.queries(of: n.id)) { b in BufferRow(buffer: b).tag(b.id.id) }
                    if model.channels(of: n.id).isEmpty && model.queries(of: n.id).isEmpty {
                        Button { sheet = .newChannel(n.id) } label: {
                            Label("Start a channel", systemImage: "number").foregroundStyle(Theme.dim)
                        }
                        .accessibilityIdentifier("start-channel")
                    }
                } header: {
                    NetworkHeader(network: n, sheet: $sheet)
                }
            }
        }
        .listStyle(.sidebar)
        .refreshable { await model.reloadAll() }
    }

    /// Only what can be moved: networks (when there's more than one), then each network's
    /// sections and channels. A channel can be dropped into any section of its network.
    private var arrangeList: some View {
        List {
            if model.networks.count > 1 {
                Section("Networks") {
                    ForEach(model.networks) { n in Text(n.name) }
                        .onMove { from, to in Task { await model.arrangeNetworks(from: from, to: to) } }
                }
            }
            ForEach(model.networks) { n in
                let items = model.sidebarItems(of: n.id)
                Section {
                    ForEach(items) { item in
                        switch item {
                        case .section(let net, let name): SectionHeaderRow(network: net, name: name)
                        case .channel(let b): BufferRow(buffer: b)
                        }
                    }
                    .onMove { from, to in Task { await model.arrange(n.id, items: items, from: from, to: to) } }
                    if items.isEmpty {
                        Text("No channels").foregroundStyle(Theme.faint)
                    }
                } header: {
                    Text(n.name).font(.subheadline.weight(.semibold)).foregroundStyle(Theme.fg).textCase(nil)
                } footer: {
                    if n.id == model.networks.last?.id {
                        Text("Only you see this order and these sections, on all your devices. Channels you haven't moved stay in the groups everyone sees.")
                    }
                }
            }
        }
        .listStyle(.sidebar)
        .environment(\.editMode, .constant(.active))
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .topBarLeading) {
            Button { sheet = .settings } label: { Image(systemName: "gearshape") }
                .accessibilityLabel("Settings")
        }
        if arranging || !model.networks.isEmpty {
            ToolbarItem(placement: .topBarTrailing) {
                if arranging {
                    Button("Done") { arranging = false }.fontWeight(.semibold)
                } else {
                    Button { arranging = true } label: { Image(systemName: "arrow.up.arrow.down") }
                        .accessibilityLabel("Arrange sidebar")
                        .accessibilityIdentifier("arrange-sidebar")
                }
            }
        }
        ToolbarItem(placement: .topBarTrailing) {
            Menu {
                Button { sheet = .join() } label: { Label("Join a network", systemImage: "person.badge.plus") }
                Button { sheet = .create() } label: { Label("Create a network", systemImage: "mountain.2") }
            } label: {
                Image(systemName: "plus")
            }
            .accessibilityLabel("Add network")
        }
    }
}

private struct EmptyDetail: View {
    var body: some View {
        ZStack {
            Theme.chat.ignoresSafeArea()
            VStack(spacing: 12) {
                MountainMark(size: 88).opacity(0.85)
                Text("Pick a channel or a conversation").foregroundStyle(Theme.muted)
            }
        }
    }
}

struct BufferRow: View {
    let buffer: BufferDTO

    var body: some View {
        HStack(spacing: 10) {
            icon.frame(width: 18).foregroundStyle(Theme.dim)
            HStack(spacing: 4) {
                Text(name)
                    .fontWeight(buffer.unread > 0 ? .semibold : .regular)
                    .foregroundStyle(buffer.unread > 0 ? Theme.fg : Theme.dim)
                    .lineLimit(1)
                if buffer.inviteOnly { Image(systemName: "envelope").font(.caption2).foregroundStyle(Theme.faint) }
                if buffer.notify == .quiet { Image(systemName: "bell.slash").font(.caption2).foregroundStyle(Theme.faint) }
            }
            Spacer()
            if buffer.mentions > 0 || buffer.forYou > 0 {
                Badge(count: max(buffer.mentions, buffer.forYou), strong: true)
            } else if buffer.unread > 0 {
                Badge(count: buffer.unread)
            }
        }
        .accessibilityElement(children: .combine)
    }

    /// Secret channels show a lock in place of `#`; DMs a person.
    private var secret: Bool { buffer.id.isChannel && buffer.title.contains("~") }

    private var name: String {
        // The network buffer's title is the network's name, which the section header shows.
        if buffer.id.isNetwork { return "Network" }
        if secret, buffer.title.hasPrefix("#") { return String(buffer.title.dropFirst()) }
        if buffer.id.isChannel, buffer.title.hasPrefix("#") { return String(buffer.title.dropFirst()) }
        return buffer.title
    }

    @ViewBuilder private var icon: some View {
        if buffer.id.isNetwork {
            Image(systemName: "antenna.radiowaves.left.and.right")
        } else if buffer.id.isQuery {
            Image(systemName: "person")
        } else if secret {
            Image(systemName: "lock.fill")
        } else {
            Image(systemName: "number")
        }
    }
}

/// A channel in the sidebar, with the moves of my own layout (SPEC §8.10) in its context menu.
private struct ChannelRow: View {
    @Environment(AppModel.self) private var model
    let buffer: BufferDTO
    @State private var naming = false
    @State private var newName = ""

    private var net: String { buffer.id.network ?? "" }
    private var current: String { AppModel.section(of: buffer) }

    var body: some View {
        let channels = model.channels(of: net)
        BufferRow(buffer: buffer)
            .contextMenu {
                Menu {
                    if !current.isEmpty {
                        Button("No section") { Task { await model.moveChannel(buffer.id, to: "") } }
                    }
                    ForEach(model.sections(of: net).filter { $0 != current }, id: \.self) { s in
                        Button(s) { Task { await model.moveChannel(buffer.id, to: s) } }
                    }
                    Button { newName = ""; naming = true } label: { Label("New section…", systemImage: "plus") }
                } label: {
                    Label("Move to section", systemImage: "folder")
                }
                Button { Task { await model.stepChannel(buffer.id, up: true) } } label: { Label("Move up", systemImage: "arrow.up") }
                    .disabled(channels.first?.id == buffer.id)
                Button { Task { await model.stepChannel(buffer.id, up: false) } } label: { Label("Move down", systemImage: "arrow.down") }
                    .disabled(channels.last?.id == buffer.id)
            }
            .alert("New section", isPresented: $naming) {
                TextField("Name", text: $newName)
                Button("Cancel", role: .cancel) {}
                Button("Move") {
                    let name = newName.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !name.isEmpty { Task { await model.moveChannel(buffer.id, to: name) } }
                }
            } message: {
                Text("Only you see your sections, on all your devices.")
            }
    }
}

/// The header of one of my own sidebar sections (SPEC §8.10): rename it or move it.
private struct SectionHeaderRow: View {
    @Environment(AppModel.self) private var model
    let network: String
    let name: String
    @State private var renaming = false
    @State private var newName = ""

    var body: some View {
        let sections = model.sections(of: network)
        HStack {
            Text(name).font(.caption.weight(.semibold)).foregroundStyle(Theme.faint).lineLimit(1)
            Spacer()
            Menu {
                actions(sections)
            } label: {
                Image(systemName: "ellipsis").font(.caption).foregroundStyle(Theme.faint)
            }
            .accessibilityLabel("\(name) section actions")
        }
        .accessibilityAddTraits(.isHeader)
        .contextMenu { actions(sections) }
        .alert("Rename section", isPresented: $renaming) {
            TextField("Name", text: $newName)
            Button("Cancel", role: .cancel) {}
            Button("Rename") {
                let to = newName.trimmingCharacters(in: .whitespacesAndNewlines)
                if to != name { Task { await model.renameSection(network, from: name, to: to) } }
            }
        } message: {
            Text("A name another section has puts the two together. No name moves its channels to the top.")
        }
    }

    @ViewBuilder private func actions(_ sections: [String]) -> some View {
        Button { newName = name; renaming = true } label: { Label("Rename section…", systemImage: "pencil") }
        Button { Task { await model.stepSection(network, name: name, up: true) } } label: { Label("Move section up", systemImage: "arrow.up") }
            .disabled(sections.first == name)
        Button { Task { await model.stepSection(network, name: name, up: false) } } label: { Label("Move section down", systemImage: "arrow.down") }
            .disabled(sections.last == name)
    }
}

private struct NetworkHeader: View {
    @Environment(AppModel.self) private var model
    let network: NetworkDTO
    @Binding var sheet: HomeSheet?
    @State private var confirmReset = false

    var body: some View {
        HStack {
            Button { sheet = .network(network.id) } label: {
                HStack(spacing: 4) {
                    Text(network.name).font(.subheadline.weight(.semibold)).foregroundStyle(Theme.fg)
                    if network.iAmOp { Text("@").font(.subheadline.monospaced()).foregroundStyle(Theme.accent) }
                    // Its server is behind the newest release; Network details say which.
                    if let latest = model.serverUpdate(network.serverUrl) {
                        Image(systemName: "info.circle").font(.caption).foregroundStyle(Theme.accent)
                            .accessibilityLabel("server update \(latest) available")
                            .accessibilityIdentifier("server-update")
                    }
                }
            }
            .buttonStyle(.plain)
            Spacer()
            Menu {
                Button { sheet = .newChannel(network.id) } label: { Label("New channel", systemImage: "number") }
                Button { sheet = .newQuery(network.id) } label: { Label("Message someone", systemImage: "person") }
                Button { sheet = .directory(network.id) } label: { Label("Browse channels", systemImage: "list.bullet") }
                if network.iAmOp {
                    Button { sheet = .invite(network.id) } label: { Label("Invite someone", systemImage: "qrcode") }
                }
                Button { sheet = .network(network.id) } label: { Label("Network details", systemImage: "info.circle") }
                Section {
                    if model.networks.count > 1 {
                        Button { Task { await model.stepNetwork(network.id, up: true) } } label: { Label("Move up", systemImage: "arrow.up") }
                            .disabled(model.networks.first?.id == network.id)
                        Button { Task { await model.stepNetwork(network.id, up: false) } } label: { Label("Move down", systemImage: "arrow.down") }
                            .disabled(model.networks.last?.id == network.id)
                    }
                    Button { confirmReset = true } label: { Label("Reset layout", systemImage: "arrow.uturn.backward") }
                }
            } label: {
                Image(systemName: "ellipsis.circle").foregroundStyle(Theme.dim)
            }
            .accessibilityLabel("\(network.name) actions")
        }
        .textCase(nil)
        .confirmationDialog("Reset your layout in \(network.name)?", isPresented: $confirmReset, titleVisibility: .visible) {
            Button("Reset layout", role: .destructive) { Task { await model.resetLayout(network.id) } }
        } message: {
            Text("Your sections and channel order here go back to the shared groups, on all your devices.")
        }
    }
}

private struct WelcomeCard: View {
    @Binding var sheet: HomeSheet?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("No networks yet").font(.title3.weight(.semibold))
            Text("A network starts from a link. Someone who runs a rainshadow server gives you a creation link; anyone already on a network (an op) can give you an invite link or QR code.")
                .font(.subheadline).foregroundStyle(Theme.dim)
            Button { sheet = .join() } label: { Text("Join with an invite") }
                .buttonStyle(.primary)
                .accessibilityIdentifier("welcome-join")
            Button { sheet = .create() } label: {
                Text("Create a network").frame(maxWidth: .infinity, minHeight: 24)
            }
            .buttonStyle(.bordered)
            .accessibilityIdentifier("welcome-create")
        }
        .padding(18)
        .background(RoundedRectangle(cornerRadius: 16).fill(Theme.raised))
        .padding(.vertical, 8)
    }
}

/// Offline is weather, not an alarm (REDESIGN): rain-coloured, with a retry.
struct OfflineBanner: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "cloud.rain").foregroundStyle(Theme.rain)
            VStack(alignment: .leading, spacing: 2) {
                ForEach(model.offline.keys.sorted(), id: \.self) { url in
                    let q = model.offline[url]?.queued ?? 0
                    Text("\(Fmt.host(url)) is out of reach").font(.subheadline.weight(.medium))
                    Text(q > 0 ? "\(q) message\(q == 1 ? "" : "s") waiting to go out" : "Messages will wait until it's back")
                        .font(.caption).foregroundStyle(Theme.dim)
                }
            }
            Spacer()
            Button("Retry") { Task { try? await Core.shared.run("retry_now") } }
                .font(.caption.weight(.semibold))
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 12).fill(Theme.rain.opacity(0.12)))
    }
}

/// A newer release than this build. TestFlight installs it; this just says so, since the
/// app can be open for days without a trip to TestFlight.
struct UpdateBanner: View {
    let update: UpdateCheck

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "arrow.down.circle").foregroundStyle(Theme.accent)
            VStack(alignment: .leading, spacing: 2) {
                Text("rainshadow \(update.latest ?? "") is available").font(.subheadline.weight(.medium))
                Text("You have \(update.current). Update in TestFlight.").font(.caption).foregroundStyle(Theme.dim)
            }
            Spacer()
            if let url = URL(string: "itms-beta://") {
                Link("Open", destination: url).font(.caption.weight(.semibold))
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 12).fill(Theme.accent.opacity(0.12)))
        .accessibilityIdentifier("update-banner")
    }
}

/// A device link on its way (SPEC §3.2): the link is out, the new device is in and its
/// history is going, or that's done. Tapping opens the sheet with the details. Lives on the
/// home screen rather than only in the sheet, which a lock throws away.
struct DeviceLinkBanner: View {
    @Environment(AppModel.self) private var model
    let link: AppModel.DeviceLink
    let open: () -> Void

    private var transfers: [HistoryTransferDTO] { model.deviceLinkTransfers }
    private var failed: [HistoryTransferDTO] { transfers.filter { $0.state == "failed" } }
    private var netsDone: Int { Set(transfers.filter { $0.state == "done" }.map(\.network)).count }
    private var netsTotal: Int { model.networks.count }
    private var running: Bool { model.deviceLinkRunning }

    private var title: String {
        if let a = link.arrived {
            if model.deviceLinkOwed { return "Sending \(a.name) your history…" }
            if !failed.isEmpty { return "\(a.name) is in, but some history didn't go" }
            return "\(a.name) is in"
        }
        return link.expired ? "That device link ran out" : "Adding another device…"
    }

    private var detail: String {
        if link.arrived != nil {
            if model.deviceLinkOwed {
                return netsTotal > 1 ? "\(netsDone) of \(netsTotal) networks done. Keep rainshadow in front." : "Channels, direct messages and the last 7 days. Keep rainshadow in front."
            }
            if !failed.isEmpty { return "Tap for details. It can ask again there with /device history." }
            return "It has your channels, direct messages and the last 7 days of history."
        }
        return link.expired ? "Tap to make a new one." : "Waiting for it to scan or paste the link. The screen stays on; don't switch apps."
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            if running {
                ProgressView().controlSize(.small).padding(.top, 2)
            } else if link.expired {
                Image(systemName: "clock").foregroundStyle(Theme.muted)
            } else {
                Image(systemName: failed.isEmpty ? "checkmark.circle.fill" : "exclamationmark.triangle")
                    .foregroundStyle(failed.isEmpty ? Theme.sage : Theme.danger)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.subheadline.weight(.medium))
                Text(detail).font(.caption).foregroundStyle(Theme.dim)
            }
            Spacer()
            if !running {
                Button(link.expired ? "Dismiss" : "Done") { model.clearDeviceLink() }
                    .font(.caption.weight(.semibold))
                    .buttonStyle(.borderless)
                    .accessibilityIdentifier("device-link-banner-done")
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 12).fill(Theme.accent.opacity(0.12)))
        .contentShape(Rectangle())
        .onTapGesture(perform: open)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityHint("Shows the details")
        .accessibilityIdentifier("device-link-banner")
    }
}

private struct PendingJoinRow: View {
    @Environment(AppModel.self) private var model
    let join: PendingJoinDTO

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                ProgressView().controlSize(.small)
                Text("Joining as \(join.nick)").font(.subheadline)
                Spacer()
                Button("Cancel", role: .destructive) {
                    Task {
                        try? await Core.shared.run("cancel_join", ["id": .s(join.id)])
                        await model.refreshPendingJoins()
                    }
                }
                .font(.caption)
            }
            if let code = join.linkCode {
                // SPEC §3.2: adding this device; the other device lets it in once this is typed there.
                Text("Type this code on your other device:").font(.caption).foregroundStyle(Theme.dim)
                Text("\(code.prefix(3)) \(code.dropFirst(3))").font(.title.monospaced()).foregroundStyle(Theme.fg)
                    .accessibilityIdentifier("pending-join-code")
            }
            Text("Your inviter's app lets you in when it's online. Their fingerprint:")
                .font(.caption).foregroundStyle(Theme.dim)
            Text(Fmt.fingerprint(join.inviterFingerprint)).font(.caption.monospaced()).foregroundStyle(Theme.fg)
        }
    }
}

struct ToastView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if let t = model.toast {
            HStack(alignment: .top) {
                Text(t).font(.footnote).foregroundStyle(Theme.fg)
                Spacer()
                Button { model.toast = nil } label: { Image(systemName: "xmark").foregroundStyle(Theme.dim) }
                    .accessibilityLabel("Dismiss")
            }
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12).fill(Theme.raised).shadow(radius: 8))
            .padding()
            .transition(.move(edge: .bottom).combined(with: .opacity))
            .task(id: t) {
                try? await Task.sleep(for: .seconds(6))
                if model.toast == t { model.toast = nil }
            }
        }
    }
}
