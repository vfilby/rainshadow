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
                case .deviceLink(let n, let details): DeviceLinkView(networkId: n, details: details)
                case .newChannel(let n): NewChannelView(networkId: n, select: select)
                case .newQuery(let n): NewQueryView(networkId: n, select: select)
                case .directory(let n): DirectoryView(networkId: n, select: select)
                case .forYou: ForYouView(select: select)
                case .recovery: RecoveryView()
                case .recoveryKey(let k, let rotated): RecoveryKeyView(key: k, rotated: rotated)
                case .recoveryLink(let n, let nick): RecoveryLinkView(networkId: n, nick: nick)
                case .removeDevice(let n, let target): RemoveDeviceView(networkId: n, target: target)
                }
            }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { CloseButton() }
            }
        }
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
    @State private var recoveryKey = ""
    @State private var error: String?
    @State private var busy = false

    /// A device link (SPEC §3.2): this phone becomes another device of someone already on
    /// the network, so there's no nick to pick.
    private var isDeviceLink: Bool { link.contains("/device?") }
    /// A recovery link (SPEC §3.3): this phone takes an identity back with its recovery key.
    private var isRecoverLink: Bool { link.contains("/recover?") }

    var body: some View {
        Form {
            Section {
                LinkField(title: "rainshadow://…", link: $link)
            } header: {
                Text(isDeviceLink ? "Device link" : isRecoverLink ? "Recovery link" : "Invite link")
            } footer: {
                if isDeviceLink {
                    Text("From /device link on your other device. This phone joins as you, with your nick, channels and the last week of history, once that device is online; your other networks follow.")
                } else if isRecoverLink {
                    Text("Someone on the network made this for you. Only your recovery key can use it. When their device admits you, every other device you had there is removed.")
                } else {
                    Text("Single-use. Your inviter's app admits you when it's online; you'll see their fingerprint while you wait. Compare it with them.")
                }
            }
            if !isDeviceLink {
                Section {
                    TextField(isRecoverLink ? "The nick you had" : "Your nick", text: $nick)
                        .textInputAutocapitalization(.never).autocorrectionDisabled().accessibilityIdentifier("nick")
                } header: { Text("You") } footer: {
                    if isRecoverLink { Text("Use the nick you had; it is still yours.") }
                }
            }
            if isRecoverLink {
                Section {
                    SecureField("XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX", text: $recoveryKey)
                        .textInputAutocapitalization(.characters).autocorrectionDisabled().accessibilityIdentifier("recovery-key")
                } header: { Text("Recovery key") } footer: {
                    Text("The 32 characters you wrote down when you set it up. Typos are caught; O, I and L read as 0 and 1.")
                }
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            Section {
                Button {
                    Task { await join() }
                } label: {
                    if busy { ProgressView() } else { Text(isDeviceLink ? "Add this device" : isRecoverLink ? "Take it back" : "Join") }
                }
                .disabled(link.isEmpty || (nick.isEmpty && !isDeviceLink) || (isRecoverLink && recoveryKey.isEmpty) || busy)
                .accessibilityIdentifier("join-network")
            } footer: {
                CommandHint(command: isRecoverLink ? "/network recover <link> <nick> --key <recovery key>" : "/network join <link> <nick>")
            }
        }
        .navigationTitle(isRecoverLink ? "Take your identity back" : "Join a network")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func join() async {
        busy = true
        defer { busy = false; recoveryKey = "" }
        do {
            if isDeviceLink {
                try await Core.shared.run("add_device", ["link": .s(link)])
            } else if isRecoverLink {
                try await Core.shared.run("recover_network", ["link": .s(link), "nick": .s(nick), "recoveryKey": .s(recoveryKey)])
            } else {
                try await Core.shared.run("join_network", ["link": .s(link), "nick": .s(nick)])
            }
            await model.refreshPendingJoins()
            dismiss()
        } catch { self.error = error.localizedDescription }
    }
}

// MARK: - Account recovery (SPEC §3.3)

/// Settings → Recovery: status, set up (shows the key once), gating, replace, forget.
struct RecoveryView: View {
    @Environment(AppModel.self) private var model
    @State private var status: RecoveryStatusDTO?
    /// A freshly made key, shown once in its own sheet.
    @State private var shownKey: ShownKey?
    @State private var mode: Mode = .idle
    @State private var gatingTo = true
    @State private var key = ""
    @State private var error: String?
    @State private var busy = false

    enum Mode { case idle, gating, rotate }
    struct ShownKey: Identifiable {
        let key: String
        let rotated: Bool
        var id: String { key }
    }

    var body: some View {
        Form {
            if let st = status {
                if mode == .idle {
                    if st.setUp {
                        Section {
                            ForEach(st.networks) { n in
                                LabeledContent(n.name, value: stateText(n))
                            }
                        } header: { Text("Recovery key set up") } footer: {
                            Text("If every device is lost, it brings your identity back with a recovery link from anyone on a network. If one is stolen, it is what lets the rest of your devices remove it without being removed first.")
                        }
                        Section {
                            Toggle("Removing a device asks for the key", isOn: Binding(
                                get: { st.gating },
                                set: { on in Task { await gating(on, typed: nil) } }))
                                .disabled(busy)
                        } footer: {
                            Text("Off: any of your devices can remove another, so a stolen unlocked device can lock you out. Recovering always turns it back on.")
                        }
                        Section {
                            Button("Replace the key…") { mode = .rotate; key = ""; error = nil }
                            if st.keyCached {
                                Button("Forget the key held in memory") {
                                    Task { do { try await Core.shared.run("forget_recovery_key"); await refresh() } catch { self.error = error.localizedDescription } }
                                }
                            }
                        }
                    } else {
                        Section {
                            Button {
                                Task { await setup() }
                            } label: { if busy { ProgressView() } else { Text("Set up a recovery key") } }
                            .disabled(busy)
                        } header: { Text("No recovery key yet") } footer: {
                            Text("Without one, a lost or stolen device is handled only by your other devices, and losing them all loses the identity. The key is 32 characters shown once; you write it down.")
                        }
                        if st.suggested {
                            Section {
                                Button("Don't ask again") {
                                    Task { do { try await Core.shared.run("skip_recovery"); await refresh() } catch { self.error = error.localizedDescription } }
                                }
                                .accessibilityIdentifier("recovery-skip")
                            } footer: {
                                Text("You can still set one up here any time.")
                            }
                        }
                    }
                } else {
                    Section {
                        SecureField("XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX", text: $key)
                            .textInputAutocapitalization(.characters).autocorrectionDisabled()
                    } header: { Text(mode == .gating ? "Recovery key" : "Current recovery key") } footer: {
                        Text(mode == .gating
                            ? "Turning that \(gatingTo ? "on" : "off") where your identity is already bound re-signs the bindings, which takes your recovery key."
                            : "A new key replaces the old one on every network where your identity is bound. The old key is needed once more.")
                    }
                    Section {
                        Button {
                            Task {
                                if mode == .gating { await gating(gatingTo, typed: key) } else { await rotate() }
                            }
                        } label: { if busy { ProgressView() } else { Text(mode == .gating ? (gatingTo ? "Turn on" : "Turn off") : "Replace the key") } }
                        .disabled(busy || key.isEmpty)
                        Button("Cancel", role: .cancel) { mode = .idle; key = ""; error = nil }
                    }
                }
            } else {
                ProgressView()
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            Section { } footer: { CommandHint(command: "/recovery") }
        }
        .navigationTitle("Recovery")
        .navigationBarTitleDisplayMode(.inline)
        .sheet(item: $shownKey) { k in
            NavigationStack { RecoveryKeyView(key: k.key, rotated: k.rotated) }
        }
        .task {
            while !Task.isCancelled {
                await refresh()
                try? await Task.sleep(for: .seconds(5))
            }
        }
    }

    private func stateText(_ n: NetworkRecoveryDTO) -> String {
        if n.bound { return n.gating ? "protected, removing a device takes the key" : "protected" }
        if !n.waitingOn.isEmpty { return "not yet: \(n.waitingOn.joined(separator: ", ")) \(n.waitingOn.count == 1 ? "runs" : "run") an older rainshadow" }
        return "binding shortly"
    }

    private func refresh() async {
        do { status = try await Core.shared.call("recovery_status") } catch { self.error = error.localizedDescription }
    }

    private func setup() async {
        busy = true
        defer { busy = false }
        do {
            let data = try await Core.shared.raw("recovery_setup", [:], body: nil)
            let k = String(decoding: data, as: UTF8.self)
            shownKey = ShownKey(key: k, rotated: false)
        } catch { self.error = error.localizedDescription }
    }

    private func gating(_ on: Bool, typed: String?) async {
        busy = true
        defer { busy = false }
        do {
            try await Core.shared.run("set_recovery_gating", ["on": .b(on), "recoveryKey": .opt(typed)])
            mode = .idle; key = ""; error = nil
            await refresh()
        } catch let e as CoreError {
            if e.kind == "recovery_key_required" && typed == nil { gatingTo = on; mode = .gating; error = nil } else { error = e.message }
        } catch { self.error = error.localizedDescription }
    }

    private func rotate() async {
        busy = true
        defer { busy = false; key = "" }
        do {
            let data = try await Core.shared.raw("recovery_rotate", ["oldKey": .s(key)], body: nil)
            let k = String(decoding: data, as: UTF8.self)
            mode = .idle; error = nil
            await refresh()
            shownKey = ShownKey(key: k, rotated: true)
        } catch { self.error = error.localizedDescription }
    }
}

/// The recovery key, shown once. Nothing stores it; the owner writes it down.
struct RecoveryKeyView: View {
    @Environment(\.dismiss) private var dismiss
    let key: String
    let rotated: Bool
    @State private var copied = false
    @State private var confirmClose = false

    var body: some View {
        Form {
            Section {
                Text(key).font(.title3.monospaced()).textSelection(.enabled).accessibilityIdentifier("recovery-key")
                Button {
                    Platform.copySecret(key); copied = true
                } label: { Label(copied ? "Copied (clears in 2 minutes)" : "Copy key", systemImage: copied ? "checkmark" : "doc.on.doc") }
            } footer: {
                Text("Write these 32 characters down and keep them somewhere safe, or put them in a password manager that isn't only on this iPhone. They are shown only now and stored nowhere.")
            }
            Section("What it does") {
                Text("If every device is lost, this key and a recovery link from anyone on a network bring your identity back there: same nick, same channels.")
                Text("If a device is stolen, your other devices need this key before one of them can remove another, so the thief can't lock you out.")
                Text(rotated ? "The old key stops working on each network as the new binding lands." : "Each network you're on is bound to it over the next minute; Settings → Recovery shows which.")
            }
            Section {
                Button("I wrote it down") { dismiss() }
            }
        }
        .navigationTitle(rotated ? "Your new recovery key" : "Your recovery key")
        .navigationBarTitleDisplayMode(.inline)
        .interactiveDismissDisabled(true)
    }
}

/// A recovery link for a member who lost every device: QR for a phone, copy for a computer.
struct RecoveryLinkView: View {
    @Environment(AppModel.self) private var model
    let networkId: String
    let nick: String
    @State private var link: String?
    @State private var error: String?
    @State private var copied = false

    var body: some View {
        Form {
            if let link {
                Section {
                    if let img = QR.image(link) {
                        Image(uiImage: img).interpolation(.none).resizable().scaledToFit()
                            .frame(maxWidth: 260).padding(12)
                            .background(RoundedRectangle(cornerRadius: 12).fill(.white))
                            .frame(maxWidth: .infinity)
                            .accessibilityIdentifier("recovery-qr")
                    }
                    Button {
                        Platform.copy(link); copied = true
                    } label: { Label(copied ? "Copied" : "Copy recovery link", systemImage: copied ? "checkmark" : "doc.on.doc") }
                    .accessibilityIdentifier("copy-recovery-link")
                } footer: {
                    Text("Give it to \(nick). On their new device they type their recovery key with it and are themselves again: same nick, same channels. Every device they had here is removed the moment this device admits them. Works once, for 7 days, and only with their recovery key. Keep rainshadow open until they're in: this device is the one that admits them.")
                }
            } else if error == nil {
                ProgressView()
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            Section { } footer: { CommandHint(command: "/recovery link \(nick)") }
        }
        .navigationTitle("Recovery link for \(nick)")
        .navigationBarTitleDisplayMode(.inline)
        .task {
            do { link = try await Core.shared.call("create_recovery_link", ["network": .s(networkId), "nick": .s(nick)]) }
            catch { self.error = error.localizedDescription }
        }
    }
}

/// `/device remove` where recovery gating is on: the key is needed.
struct RemoveDeviceView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let networkId: String
    let target: String
    @State private var key = ""
    @State private var error: String?
    @State private var busy = false

    var body: some View {
        Form {
            Section {
                SecureField("Recovery key", text: $key).textInputAutocapitalization(.characters).autocorrectionDisabled()
            } footer: {
                Text("Taking \(target) off \(model.network(networkId)?.name ?? "this network") (and every other network it's on) needs your recovery key: you turned on asking for it, so a stolen device can't remove the others.")
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
            Section {
                Button("Remove device", role: .destructive) {
                    Task {
                        busy = true
                        defer { busy = false; key = "" }
                        do {
                            try await Core.shared.run("remove_device", ["network": .s(networkId), "fingerprint": .s(target), "recoveryKey": .s(key)])
                            dismiss()
                        } catch { self.error = error.localizedDescription }
                    }
                }
                .disabled(key.isEmpty || busy)
            }
        }
        .navigationTitle("Remove a device")
        .navigationBarTitleDisplayMode(.inline)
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
/// What happens next (the new device arriving, its history going out, SPEC §8.10) is the
/// model's `deviceLink`, not this sheet's: the home screen's banner follows it, the screen
/// stays awake meanwhile, and closing this sheet changes nothing. `details` opens it on the
/// link that's running or just finished, without making a new one.
struct DeviceLinkView: View {
    @Environment(AppModel.self) private var model
    let networkId: String
    var details = false
    @State private var error: String?
    @State private var copied = false
    @State private var busy = false
    /// The code the new device shows (SPEC §3.2).
    @State private var code = ""
    private var codeDigits: String { code.filter(\.isNumber) }

    private var dl: AppModel.DeviceLink? { model.deviceLink }

    private func confirm() async {
        busy = true
        error = nil
        defer { busy = false }
        do {
            try await model.confirmDeviceLink(code: codeDigits)
            code = ""
        } catch { self.error = error.localizedDescription }
    }
    private var transfers: [HistoryTransferDTO] { model.deviceLinkTransfers }
    private var failed: [HistoryTransferDTO] { transfers.filter { $0.state == "failed" } }
    private var netsDone: Int { Set(transfers.filter { $0.state == "done" }.map(\.network)).count }
    private var netsTotal: Int { model.networks.count }
    private var owed: Bool { model.deviceLinkOwed }

    var body: some View {
        Form {
            if let dl, let arrived = dl.arrived {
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
                        Text("The screen stays on until this is done. Switching apps or locking the phone stops it until you come back. You can close this sheet; the home screen shows how it's going.")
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
                if !owed {
                    Section {
                        Button { Task { await make(fresh: true) } } label: {
                            if busy { ProgressView() } else { Text("Add another device") }
                        }
                        .disabled(busy)
                        .accessibilityIdentifier("device-link-another")
                    }
                }
            } else if let dl, let link = dl.link {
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
                    Text("Single use, 30 minutes. On another phone: Join a network, then Scan QR. On a computer: /device add <link>. The new device then shows a 6-digit code: type it here to let it in. Keep the link between your own devices. The screen stays on while this is running, but switching apps or locking the phone stops it until you come back. You can close this sheet; the home screen shows how it's going.")
                }
                let waiting = model.deviceLinkRequests.filter { $0.network == dl.network }
                if !waiting.isEmpty {
                    Section {
                        TextField("123 456", text: $code)
                            .keyboardType(.numberPad)
                            .font(.title2.monospaced())
                            .accessibilityIdentifier("device-link-code")
                        Button {
                            Task { await confirm() }
                        } label: { if busy { ProgressView() } else { Text("Let it in") } }
                        .disabled(busy || codeDigits.count != 6)
                        .accessibilityIdentifier("device-link-confirm-code")
                    } header: {
                        Text(waiting.count == 1 ? "\(waiting[0].name) asks to join as you" : "\(waiting.count) devices ask to join as you")
                    } footer: {
                        Text("Type the 6-digit code the new device shows. If it shows none, or a different one, stop: someone else has this link.")
                    }
                }
                if let n = model.network(dl.network) {
                    Section("The new device should show this fingerprint") {
                        Text(Fmt.fingerprint(n.myFingerprint)).font(.callout.monospaced())
                    }
                }
            } else if let dl, dl.expired {
                Section {
                    Text("That link has run out").font(.headline)
                    Text("Device links work once, for 30 minutes. Make a new one when the other device is ready.")
                        .font(.footnote).foregroundStyle(Theme.muted)
                    Button { Task { await make(fresh: true) } } label: {
                        if busy { ProgressView() } else { Text("Make a new link") }
                    }
                    .disabled(busy)
                    .accessibilityIdentifier("device-link-again")
                }
                .accessibilityIdentifier("device-link-expired")
            } else if error == nil {
                Section { ProgressView() }
            }
            if let error { Section { Text(error).foregroundStyle(Theme.danger) } }
        }
        .navigationTitle("Add another device")
        .navigationBarTitleDisplayMode(.inline)
        .task { await make(fresh: false) }
    }

    /// Make the link: always for `/device link` unless one is still running (then that one
    /// shows), never when opened from the banner, which is there to look.
    private func make(fresh: Bool) async {
        if details && !fresh { return }
        if !fresh && model.deviceLinkRunning { return }
        busy = true
        error = nil
        copied = false
        defer { busy = false }
        do {
            try await model.startDeviceLink(network: networkId, fresh: true)
        } catch { self.error = error.localizedDescription }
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
            AvatarView(memberId: member.id, avatar: member.avatar, size: 28)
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
    /// SPEC §3.3: recovery gating is on and my other devices are on the network, so leaving
    /// takes the recovery key (which removes them by commit).
    @State private var leaveKey = ""
    @State private var leaveNeedsKey = false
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
                        AvatarView(memberId: n.myMember, avatar: model.myAvatar, size: 28)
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
                Button("Leave network", role: .destructive) { Task { await leave(key: nil) } }
            } message: {
                Text("You leave every channel and conversation in it. Getting back in needs a new invite.")
            }
            .alert("Your recovery key", isPresented: $leaveNeedsKey) {
                SecureField("XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX", text: $leaveKey)
                Button("Leave network", role: .destructive) { Task { await leave(key: leaveKey) } }
                Button("Cancel", role: .cancel) { leaveKey = "" }
            } message: {
                Text("Your other devices are on this network, and removing them takes your recovery key.")
            }
        } else {
            Text("You're no longer on this network.").foregroundStyle(Theme.muted)
        }
    }

    private func leave(key: String?) async {
        defer { leaveKey = "" }
        do {
            try await Core.shared.run("leave_network", ["network": .s(networkId), "recoveryKey": .opt(key?.isEmpty == false ? key : nil)])
            dismiss()
        } catch let e as CoreError {
            if e.kind == "recovery_key_required" { leaveNeedsKey = true } else { error = e.message }
        } catch { self.error = error.localizedDescription }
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
                    HStack(spacing: 12) {
                        AvatarView(memberId: m.id, avatar: m.avatar, size: 56)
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
                    Section {
                        NavigationLink { RecoveryLinkView(networkId: networkId, nick: m.nick) } label: {
                            Label("Make a recovery link for \(m.nick)", systemImage: "qrcode")
                        }
                    } footer: {
                        Text("For when \(m.nick) lost every device or had one stolen: only their recovery key can use the link.")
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
        .task(id: model.membersVersion["net:\(networkId)"]) { await load() }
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
                            Text(model.buffers[item.line.buffer.id]?.title ?? "").font(.caption.weight(.semibold)).lineLimit(1)
                            Text(item.reason.label).font(.caption).foregroundStyle(Theme.accent)
                            Spacer()
                            Text(Fmt.lineTime(item.line.date)).font(.caption2).foregroundStyle(Theme.muted).lineLimit(1).fixedSize()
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
