// The rainshadow palette (apps/rainshadow-desktop/src/app.css): lee night (dark, the
// default) and lee day (light). Alpenglow accent; mentions are the accent ("for you").

import SwiftUI
import UIKit

extension Color {
    init(hex: UInt32) {
        self.init(.sRGB,
                  red: Double((hex >> 16) & 0xff) / 255,
                  green: Double((hex >> 8) & 0xff) / 255,
                  blue: Double(hex & 0xff) / 255)
    }

    /// A colour that follows light/dark mode.
    static func dyn(_ dark: UInt32, _ light: UInt32) -> Color {
        Color(UIColor { t in
            let hex = t.userInterfaceStyle == .light ? light : dark
            return UIColor(red: CGFloat((hex >> 16) & 0xff) / 255,
                           green: CGFloat((hex >> 8) & 0xff) / 255,
                           blue: CGFloat(hex & 0xff) / 255, alpha: 1)
        })
    }
}

enum Theme {
    static let bg = Color.dyn(0x10131e, 0xf3eee2)
    static let chat = Color.dyn(0x141826, 0xfaf7f0)
    static let raised = Color.dyn(0x1b2031, 0xfffdf8)
    static let sunk = Color.dyn(0x0b0d16, 0xefe9dc)
    static let sidebar = Color.dyn(0x0d0f19, 0xece5d4)
    static let fg = Color.dyn(0xece6d3, 0x1b1d29)
    static let dim = Color.dyn(0xaaa597, 0x5c5850)
    static let muted = Color.dyn(0x939089, 0x67625a)
    static let faint = Color.dyn(0x6f6e7a, 0x8a8478)
    static let accent = Color.dyn(0xf4a988, 0xa8481e)
    static let accentFg = Color.dyn(0x1c120d, 0xfffaf3)
    static let link = Color.dyn(0xa1cae8, 0x23588a)
    static let rain = Color.dyn(0xa2b0d8, 0x4f5990)
    static let sage = Color.dyn(0x9ecba6, 0x376742)
    static let danger = Color.dyn(0xf56b76, 0xb3222e)
    static let border = Color.dyn(0x232839, 0xe0d8c5)

    /// Night sky of the mark: the lock and welcome screens.
    static let skyTop = Color(hex: 0x232b4d)
    static let skyBottom = Color(hex: 0x0c1022)
    static let moon = Color(hex: 0xece6d3)

    private static let nickDark: [UInt32] = [
        0x78cdda, 0x98cd9f, 0xd5bb7d, 0xd8acdf, 0xf0a99f, 0xb8c687,
        0x89c6ee, 0xa0bef5, 0xe9a7c3, 0x7ed0be, 0xe8b187, 0xbcb5f1,
    ]
    private static let nickLight: [UInt32] = [
        0x006c7b, 0x33733f, 0x7c5f00, 0x7f4d87, 0x964940, 0x5e6b18,
        0x116b98, 0x41629f, 0x8f4869, 0x006f5e, 0x8f521b, 0x63579b,
    ]

    /// FNV-1a over the lowercased UTF-8 nick, mod 12: the same slot as the TUI and desktop.
    static func nickSlot(_ nick: String) -> Int {
        var h: UInt32 = 0x811c9dc5
        for b in nick.lowercased().utf8 {
            h ^= UInt32(b)
            h = h &* 0x01000193
        }
        return Int(h % 12)
    }

    static func nick(_ nick: String) -> Color {
        let i = nickSlot(nick)
        return .dyn(nickDark[i], nickLight[i])
    }
}

/// The project mark (assets/rainshadow.svg): moon, rain cloud and the range.
struct MountainMark: View {
    var size: CGFloat = 120

    var body: some View {
        Image("Mark")
            .resizable()
            .interpolation(.high)
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

/// The night-sky background of the lock and welcome screens.
struct Sky: View {
    var body: some View {
        LinearGradient(colors: [Theme.skyTop, Theme.skyBottom], startPoint: .top, endPoint: .bottom)
            .ignoresSafeArea()
    }
}

/// Unread / mention badge.
struct Badge: View {
    let count: Int
    var strong = false

    var body: some View {
        Text(count > 99 ? "99+" : "\(count)")
            .font(.caption2.weight(.semibold).monospacedDigit())
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .foregroundStyle(strong ? Theme.accentFg : Theme.dim)
            .background(Capsule().fill(strong ? Theme.accent : Theme.raised))
    }
}

/// Alpenglow button with ink text (the desktop's `--accent` / `--accent-fg`).
struct PrimaryButton: ButtonStyle {
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.body.weight(.semibold))
            .foregroundStyle(Theme.accentFg)
            .frame(maxWidth: .infinity, minHeight: 24)
            .padding(.vertical, 12)
            .background(Capsule().fill(Theme.accent.opacity(enabled ? (configuration.isPressed ? 0.8 : 1) : 0.4)))
    }
}

extension ButtonStyle where Self == PrimaryButton {
    static var primary: PrimaryButton { PrimaryButton() }
}
