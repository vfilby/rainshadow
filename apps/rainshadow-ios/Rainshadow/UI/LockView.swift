import SwiftUI

/// The data dir is encrypted and the core isn't running: nothing is readable until the
/// passcode or Face ID unlocks it (SPEC §9.1).
struct LockView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.scenePhase) private var scenePhase
    @State private var passcode = ""
    @State private var triedBiometric = false
    @FocusState private var focused: Bool

    var body: some View {
        ZStack {
            Sky()
            VStack(spacing: 22) {
                Spacer()
                MountainMark(size: 112)
                Text("rainshadow").font(.largeTitle.weight(.semibold)).foregroundStyle(Theme.moon)
                Text("Locked").font(.callout).foregroundStyle(Theme.moon.opacity(0.7))

                VStack(spacing: 12) {
                    SecureField("Passcode", text: $passcode, prompt: Text("Passcode").foregroundStyle(Theme.moon.opacity(0.45)))
                        .textContentType(.password)
                        .focused($focused)
                        .submitLabel(.go)
                        .onSubmit(unlock)
                        .padding(12)
                        .background(RoundedRectangle(cornerRadius: 12).fill(Color.white.opacity(0.08)))
                        .foregroundStyle(Theme.moon)
                        .accessibilityIdentifier("passcode")

                    if let e = model.authError {
                        Text(e).font(.footnote).foregroundStyle(Color(hex: 0xf56b76))
                    }

                    Button(action: unlock) {
                        Group {
                            if model.busy { ProgressView().tint(Theme.accentFg) } else { Text("Unlock") }
                        }
                        .frame(maxWidth: .infinity, minHeight: 24)
                    }
                    .buttonStyle(.primary)
                    .disabled(passcode.isEmpty || model.busy)

                    if model.biometricReady {
                        Button {
                            Task { await model.unlockBiometric() }
                        } label: {
                            Label("Unlock with Face ID", systemImage: "faceid").frame(maxWidth: .infinity, minHeight: 24)
                        }
                        .buttonStyle(.bordered)
                        .tint(Theme.moon)
                        .disabled(model.busy)
                    }
                }
                .frame(maxWidth: 360)
                Spacer()
                Text("Messages and keys on this iPhone are encrypted. A forgotten passcode can't be recovered.")
                    .font(.caption)
                    .foregroundStyle(Theme.moon.opacity(0.55))
                    .multilineTextAlignment(.center)
            }
            .padding(28)
        }
        .onAppear(perform: autoBiometric)
        .onChange(of: scenePhase) { _, p in
            if p == .active { autoBiometric() } else if p == .background { triedBiometric = false }
        }
        .onChange(of: model.phase) { _, _ in passcode = "" }
    }

    private func unlock() {
        guard !passcode.isEmpty, !model.busy else { return }
        let p = passcode
        Task {
            await model.unlock(passcode: p)
            passcode = ""
        }
    }

    /// Offer Face ID once per lock, as soon as the app is in front.
    private func autoBiometric() {
        guard !triedBiometric, scenePhase == .active, model.biometricReady else {
            if !model.biometricReady { focused = true }
            return
        }
        triedBiometric = true
        Task { await model.unlockBiometric() }
    }
}

/// First run: choose the passcode that encrypts everything, before anything is written.
struct SetupView: View {
    @Environment(AppModel.self) private var model
    @State private var passcode = ""
    @State private var confirm = ""
    @State private var faceID = true
    @State private var step = 0

    private var minLen: Int { model.info?.minPasscodeLen ?? 8 }
    private var problem: String? {
        if passcode.count < minLen { return "At least \(minLen) characters." }
        if confirm != passcode { return "The two don't match yet." }
        return nil
    }

    var body: some View {
        ZStack {
            Sky()
            ScrollView {
                VStack(spacing: 22) {
                    MountainMark(size: 120).padding(.top, 48)
                    Text("rainshadow").font(.largeTitle.weight(.semibold)).foregroundStyle(Theme.moon)
                    Text("Gather where the storm doesn't reach.")
                        .font(.callout.italic()).foregroundStyle(Theme.moon.opacity(0.75))

                    if step == 0 { intro } else { form }
                }
                .padding(28)
                .frame(maxWidth: 460)
                .frame(maxWidth: .infinity)
            }
        }
    }

    private var intro: some View {
        VStack(alignment: .leading, spacing: 16) {
            point("lock.shield", "End-to-end encrypted", "Messages are sealed with MLS and a post-quantum key exchange before they leave this iPhone.")
            point("tray", "A server that knows nothing", "The relay stores sealed blobs under rotating, random-looking addresses. No accounts, no names.")
            point("key", "Keys stay here", "Your identity and history are encrypted on this device with a passcode you choose now.")
            Button { withAnimation { step = 1 } } label: {
                Text("Get started").frame(maxWidth: .infinity, minHeight: 24)
            }
            .buttonStyle(.primary)
            .padding(.top, 8)
            .accessibilityIdentifier("get-started")
        }
    }

    private func point(_ icon: String, _ title: String, _ text: String) -> some View {
        HStack(alignment: .top, spacing: 14) {
            Image(systemName: icon).font(.title3).foregroundStyle(Theme.accent).frame(width: 28)
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.headline).foregroundStyle(Theme.moon)
                Text(text).font(.subheadline).foregroundStyle(Theme.moon.opacity(0.72))
            }
        }
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Choose a passcode").font(.headline).foregroundStyle(Theme.moon)
            Text("It encrypts your keys and messages on this iPhone. There is no way to recover it: if you forget it, everything here is gone.")
                .font(.footnote).foregroundStyle(Theme.moon.opacity(0.72))
            SecureField("New passcode", text: $passcode, prompt: Text("Passcode (\(minLen)+ characters)").foregroundStyle(Theme.moon.opacity(0.45)))
                .textContentType(.newPassword)
                .modifier(Field())
                .accessibilityIdentifier("new-passcode")
            SecureField("Same again", text: $confirm, prompt: Text("Same again").foregroundStyle(Theme.moon.opacity(0.45)))
                .textContentType(.newPassword)
                .modifier(Field())
                .accessibilityIdentifier("confirm-passcode")
            if model.biometricOffered {
                Toggle("Unlock with Face ID", isOn: $faceID).tint(Theme.accent).foregroundStyle(Theme.moon)
            }
            if let p = problem, !passcode.isEmpty {
                Text(p).font(.footnote).foregroundStyle(Theme.moon.opacity(0.6))
            }
            if let e = model.authError {
                Text(e).font(.footnote).foregroundStyle(Color(hex: 0xf56b76))
            }
            Button {
                let (p, f) = (passcode, faceID)
                Task {
                    await model.setup(passcode: p, enableBiometric: f)
                    passcode = ""
                    confirm = ""
                }
            } label: {
                Group {
                    if model.busy { ProgressView().tint(Theme.accentFg) } else { Text("Encrypt and continue") }
                }
                .frame(maxWidth: .infinity, minHeight: 24)
            }
            .buttonStyle(.primary)
            .disabled(problem != nil || model.busy)
            .padding(.top, 4)
            .accessibilityIdentifier("encrypt")
        }
    }
}

/// Text fields on the night-sky screens.
struct Field: ViewModifier {
    func body(content: Content) -> some View {
        content
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12).fill(Color.white.opacity(0.08)))
            .foregroundStyle(Theme.moon)
    }
}
