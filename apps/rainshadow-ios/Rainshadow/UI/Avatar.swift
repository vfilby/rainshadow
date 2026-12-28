// Avatars (SPEC §8.14): a member's picture, or the default orca on a disc tinted per member.
// The orca is assets/avatar-orca.svg (viewBox 0 0 64 64) ported by hand; the tint rule is
// shared with the desktop and Android apps.

import ImageIO
import SwiftUI
import UIKit

enum AvatarTint {
    static let palette: [UInt32] = [0x5b8fb9, 0x5f9e8f, 0xb9875b, 0x8c7bb8, 0xb86b7d, 0x5a9bb0, 0x9a9652, 0x7d8b9e]

    /// FNV-1a 32-bit over the UTF-8 bytes of the member ID (base64url, as given), mod 8.
    static func slot(_ memberId: String) -> Int {
        var h: UInt32 = 0x811c9dc5
        for b in memberId.utf8 {
            h ^= UInt32(b)
            h = h &* 0x01000193
        }
        return Int(h % UInt32(palette.count))
    }

    static func color(_ memberId: String) -> Color { Color(hex: palette[slot(memberId)]) }
}

/// The orca's parts in the SVG's 64-unit box, scaled to the rect it's drawn in.
private struct OrcaPart: Shape {
    enum Part { case tail, body, dorsal, pectoral, eyePatch, belly, saddle }
    let part: Part

    func path(in rect: CGRect) -> Path {
        let s = min(rect.width, rect.height) / 64
        let ox = rect.minX + (rect.width - 64 * s) / 2
        let oy = rect.minY + (rect.height - 64 * s) / 2
        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: ox + x * s, y: oy + y * s) }
        var path = Path()
        func m(_ x: CGFloat, _ y: CGFloat) { path.move(to: p(x, y)) }
        func c(_ x1: CGFloat, _ y1: CGFloat, _ x2: CGFloat, _ y2: CGFloat, _ x: CGFloat, _ y: CGFloat) {
            path.addCurve(to: p(x, y), control1: p(x1, y1), control2: p(x2, y2))
        }
        switch part {
        case .tail:
            m(14, 36); c(11, 33, 8, 30, 4, 29); c(5.5, 32.5, 6.5, 35.5, 5.5, 40.5); c(8.5, 38.5, 11.5, 37.5, 14, 37.5)
        case .body:
            m(12, 36); c(18, 28, 32, 24.5, 45, 26.5); c(52.5, 27.8, 58, 31.5, 58, 35.5); c(58, 39.5, 51, 42.5, 42, 42.5)
            c(31, 42.5, 20, 40.5, 12, 37.5)
        case .dorsal:
            m(28.5, 27); c(29.5, 21, 29.5, 15, 28, 9); c(33.5, 13, 38.5, 20, 42, 26)
        case .pectoral:
            m(38.5, 41.5); c(37.5, 45.5, 35.5, 48.5, 32, 51); c(37.5, 50.5, 41.5, 47, 43.5, 42)
        case .eyePatch:
            // <ellipse cx="46.5" cy="30.4" rx="4.6" ry="2.1" transform="rotate(-10 46.5 30.4)"/>
            let (cx, cy, rx, ry): (CGFloat, CGFloat, CGFloat, CGFloat) = (46.5, 30.4, 4.6, 2.1)
            let e = Path(ellipseIn: CGRect(x: cx - rx, y: cy - ry, width: 2 * rx, height: 2 * ry))
            let t = CGAffineTransform(translationX: cx, y: cy)
                .rotated(by: -10 * .pi / 180)
                .translatedBy(x: -cx, y: -cy)
            let toRect = CGAffineTransform(a: s, b: 0, c: 0, d: s, tx: ox, ty: oy)
            return e.applying(t.concatenating(toRect))
        case .belly:
            m(30, 41.2); c(40, 41.6, 51, 40.6, 57.6, 36.8); c(56.4, 40.4, 50, 42.4, 42, 42.5); c(37, 42.5, 33, 42, 30, 41.2)
        case .saddle:
            m(26, 29); c(30, 27.6, 35, 27.3, 40, 28); c(35, 28.7, 30.5, 29.5, 26, 30.8)
        }
        path.closeSubpath()
        return path
    }
}

/// The default avatar: the orca on a disc of `tint`. Same colours in light and dark mode.
struct OrcaAvatar: View {
    let tint: Color
    private static let ink = Color(hex: 0x1b1f2a)
    private static let white = Color(hex: 0xf4f1ea)

    var body: some View {
        ZStack {
            Circle().fill(tint)
            OrcaPart(part: .tail).fill(Self.ink)
            OrcaPart(part: .body).fill(Self.ink)
            OrcaPart(part: .dorsal).fill(Self.ink)
            OrcaPart(part: .pectoral).fill(Self.ink)
            OrcaPart(part: .eyePatch).fill(Self.white)
            OrcaPart(part: .belly).fill(Self.white)
            OrcaPart(part: .saddle).fill(Self.white.opacity(0.55))
        }
        .clipShape(Circle())
    }
}

/// Decoded avatars by picture ID, in memory only, dropped on lock. The ID changes with the
/// picture, so an entry never goes stale. IDs that aren't a picture are remembered too, so
/// they aren't fetched again and again.
@MainActor
enum AvatarCache {
    private static var images: [String: UIImage] = [:]
    private static var failed: Set<String> = []
    private static var loading: [String: Task<UIImage?, Never>] = [:]
    private(set) static var generation = 0

    static func get(_ id: String) -> UIImage? { images[id] }

    static func clear() {
        images.removeAll()
        failed.removeAll()
        for t in loading.values { t.cancel() }
        loading.removeAll()
        generation &+= 1
    }

    /// The picture for `id`: from memory, else fetched with `avatar_image` and decoded off
    /// the main thread. nil when it can't be had or isn't an image (the orca shows).
    static func load(_ id: String) async -> UIImage? {
        if let i = images[id] { return i }
        if failed.contains(id) { return nil }
        if let t = loading[id] { return await t.value }
        let gen = generation
        let t = Task<UIImage?, Never> {
            guard let data = try? await Core.shared.raw("avatar_image", ["id": .s(id)]) else { return nil }
            return await Task.detached(priority: .utility) { decodePreview(data, maxPixels: 512) }.value
        }
        loading[id] = t
        let img = await t.value
        guard gen == generation else { return nil }
        loading[id] = nil
        if let img {
            if images.count > 300 { images.removeAll() }
            images[id] = img
        } else {
            failed.insert(id)
        }
        return img
    }
}

/// A member's avatar: their picture (round, aspect-fill) or the orca tinted by their ID.
/// `memberId` nil (a webhook entry, nobody behind it): tinted by `fallbackKey` instead.
struct AvatarView: View {
    let memberId: String?
    let avatar: String?
    var size: CGFloat = 32
    var fallbackKey: String = ""
    @State private var image: UIImage?
    @State private var shownFor: String?

    var body: some View {
        Group {
            if let image, shownFor == avatar, avatar != nil {
                Image(uiImage: image).resizable().scaledToFill()
            } else {
                OrcaAvatar(tint: AvatarTint.color(memberId ?? fallbackKey))
            }
        }
        .frame(width: size, height: size)
        .clipShape(Circle())
        .accessibilityHidden(true)
        .task(id: avatar) {
            guard let id = avatar else { image = nil; shownFor = nil; return }
            if let i = AvatarCache.get(id) { image = i; shownFor = id; return }
            let i = await AvatarCache.load(id)
            guard !Task.isCancelled else { return }
            image = i
            shownFor = id
        }
    }
}

enum AvatarPicture {
    /// A picked photo made ready for `set_avatar`: decoded (HEIC included), turned upright,
    /// at most 1024 px on the long side, re-encoded (which drops EXIF/GPS): JPEG, or PNG when
    /// it's see-through, as the core keeps that. The core crops and shrinks it to its small
    /// square. nil when it isn't an image.
    nonisolated static func prepare(_ data: Data) -> Data? {
        guard let img = UIImage(data: data), img.size.width > 0, img.size.height > 0 else { return nil }
        let longSide = max(img.size.width, img.size.height)
        let k = min(1, 1024 / longSide)
        let size = CGSize(width: max(1, (img.size.width * k).rounded()), height: max(1, (img.size.height * k).rounded()))
        let alpha: Bool = {
            switch img.cgImage?.alphaInfo {
            case .none?, .noneSkipFirst?, .noneSkipLast?: return false
            case nil: return false
            default: return true
            }
        }()
        let format = UIGraphicsImageRendererFormat.default()
        format.scale = 1
        format.opaque = !alpha
        // Drawing the UIImage applies its orientation.
        let out = UIGraphicsImageRenderer(size: size, format: format).image { _ in
            img.draw(in: CGRect(origin: .zero, size: size))
        }
        return alpha ? out.pngData() : out.jpegData(compressionQuality: 0.85)
    }
}
