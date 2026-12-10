import SwiftUI
import UIKit

/// Routes on the core's phase (setup / locked / running / error) and owns the app-level
/// security behaviour: lock on background, cover the screen in the app switcher.
struct RootView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.scenePhase) private var scenePhase
    /// Covers content whenever the app isn't active (app switcher snapshot, Control Center,
    /// the Face ID sheet), so message text never lands in a system screenshot.
    @State private var covered = false

    var body: some View {
        ZStack {
            switch model.phase {
            case nil:
                Sky()
            case .setup?:
                SetupView()
            case .locked?:
                LockView()
            case .running?:
                HomeView()
            case .error?:
                StartupErrorView()
            }
            if covered && model.phase == .running {
                PrivacyCover().transition(.opacity)
            }
        }
        .preferredColorScheme(model.phase == .running ? nil : .dark)
        .onChange(of: scenePhase) { _, new in
            NSLog("rainshadow: scene phase %@", String(describing: new))
            switch new {
            case .active:
                covered = false
            case .inactive:
                covered = true
            case .background:
                covered = true
                lockInBackground()
            @unknown default:
                covered = true
            }
        }
    }

    /// Leaving the foreground locks: the core stops and drops the data key, and every
    /// decrypted line is dropped from memory. A background task gives the shutdown time to
    /// save state before iOS suspends the app.
    private func lockInBackground() {
        // Always, not only when running: an unlock may be in flight (Argon2id takes a
        // moment), and the core refuses to start after a lock it didn't see coming.
        guard model.phase != nil else { return }
        let app = UIApplication.shared
        let task = BackgroundTask()
        task.id = app.beginBackgroundTask(withName: "lock") { task.end() }
        Task {
            await model.lock()
            task.end()
        }
    }
}

@MainActor
private final class BackgroundTask {
    var id: UIBackgroundTaskIdentifier = .invalid
    func end() {
        guard id != .invalid else { return }
        UIApplication.shared.endBackgroundTask(id)
        id = .invalid
    }
}

private struct PrivacyCover: View {
    var body: some View {
        ZStack {
            Sky()
            MountainMark(size: 120)
        }
    }
}

private struct StartupErrorView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        ZStack {
            Sky()
            VStack(spacing: 16) {
                MountainMark(size: 96)
                Text("rainshadow couldn't start").font(.title3.weight(.semibold)).foregroundStyle(Theme.moon)
                Text(model.info?.startupError ?? "").font(.callout).foregroundStyle(Theme.moon.opacity(0.8))
                    .multilineTextAlignment(.center)
                Button("Try again") {
                    Task {
                        try? await Core.shared.run("retry_startup")
                        await model.refreshInfo()
                    }
                }
                .buttonStyle(.primary)
            }
            .padding(32)
        }
    }
}
