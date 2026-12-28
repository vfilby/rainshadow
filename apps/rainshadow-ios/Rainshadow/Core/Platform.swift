// iOS-side hardening around the core's own encryption at rest.

import Foundation
import UIKit
import UniformTypeIdentifiers

enum Platform {
    /// `Library/Application Support/rainshadow` inside the app container: not visible in
    /// the Files app, excluded from iCloud/iTunes backups (MLS state restored on another
    /// device would fork the group and break forward secrecy), and NSFileProtectionComplete
    /// (unreadable while the device is locked; new files inherit the directory's class).
    static func dataDir() -> URL {
        let fm = FileManager.default
        let base = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        var dir = base.appendingPathComponent("rainshadow", isDirectory: true)
        try? fm.createDirectory(at: dir, withIntermediateDirectories: true,
                                attributes: [.protectionKey: FileProtectionType.complete,
                                             .posixPermissions: 0o700])
        harden(dir)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? dir.setResourceValues(values)
        return dir
    }

    /// Re-apply complete protection to the dir and everything in it (files the core
    /// created inherit it, but this also fixes anything from an older build).
    static func harden(_ dir: URL) {
        let fm = FileManager.default
        try? fm.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: dir.path)
        guard let e = fm.enumerator(at: dir, includingPropertiesForKeys: nil) else { return }
        for case let url as URL in e {
            try? fm.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: url.path)
        }
    }

    /// Copy a secret (an invite link): this device only (no Universal Clipboard / Handoff)
    /// and gone from the pasteboard after two minutes.
    static func copySecret(_ text: String) {
        UIPasteboard.general.setItems([[UTType.plainText.identifier: text]],
                                      options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(120)])
    }

    /// Ordinary copy (message text, fingerprints): still local-only.
    static func copy(_ text: String) {
        UIPasteboard.general.setItems([[UTType.plainText.identifier: text]], options: [.localOnly: true])
    }

    /// A shared file written for the share sheet: complete protection, in a private temp
    /// dir that `cleanExports` empties (on launch and after sharing).
    static func exportFile(name: String, data: Data) throws -> URL {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("exports", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let safe = name.replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: ":", with: "_")
        let url = dir.appendingPathComponent(safe.isEmpty ? "file" : safe)
        try data.write(to: url, options: [.completeFileProtection, .atomic])
        return url
    }

    static func cleanExports() {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("exports", isDirectory: true)
        try? FileManager.default.removeItem(at: dir)
    }
}

/// Small display helpers shared by views.
enum Fmt {
    /// Fingerprints arrive grouped from the core (`Fingerprint::grouped`), the same text
    /// every client shows for comparing out loud.
    static func fingerprint(_ s: String) -> String { s }

    static func size(_ n: Int) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(n), countStyle: .file)
    }

    static func time(_ d: Date) -> String {
        d.formatted(date: .omitted, time: .shortened)
    }

    /// A message's stamp: the time for today's (local calendar), else a short date and the
    /// time ("26 Dec, 14:02" / "Dec 26, 2:02 PM" by locale), with the year only when it
    /// isn't this year's.
    static func lineTime(_ d: Date, now: Date = Date(), calendar: Calendar = .current, locale: Locale = .current) -> String {
        let time = formatter("jmm", locale, calendar).string(from: d)
        if calendar.isDate(d, inSameDayAs: now) { return time }
        let sameYear = calendar.component(.year, from: d) == calendar.component(.year, from: now)
        // Templates, not a style: the locale's own compact order, joined without "at".
        return formatter(sameYear ? "dMMM" : "dMMMy", locale, calendar).string(from: d) + ", " + time
    }

    private static func formatter(_ template: String, _ locale: Locale, _ calendar: Calendar) -> DateFormatter {
        let key = "\(template)|\(locale.identifier)|\(calendar.identifier)|\(calendar.timeZone.identifier)"
        lineTimeLock.lock()
        defer { lineTimeLock.unlock() }
        if let f = lineTimeFormatters[key] { return f }
        let f = DateFormatter()
        f.locale = locale
        f.calendar = calendar
        f.timeZone = calendar.timeZone
        f.setLocalizedDateFormatFromTemplate(template)
        if lineTimeFormatters.count > 32 { lineTimeFormatters.removeAll() }
        lineTimeFormatters[key] = f
        return f
    }

    private static let lineTimeLock = NSLock()
    nonisolated(unsafe) private static var lineTimeFormatters: [String: DateFormatter] = [:]

    static func day(_ d: Date) -> String {
        let cal = Calendar.current
        if cal.isDateInToday(d) { return "Today" }
        if cal.isDateInYesterday(d) { return "Yesterday" }
        return d.formatted(.dateTime.weekday(.wide).day().month(.wide))
    }

    static func ago(ms: Int) -> String {
        let d = Date(timeIntervalSince1970: Double(ms) / 1000)
        return d.formatted(.relative(presentation: .named))
    }

    /// Host of a server URL, for banners.
    static func host(_ url: String) -> String {
        URL(string: url)?.host() ?? url
    }

    /// `X.Y.Z` as numbers (a leading `v` and any tail ignored); nil when it isn't a version.
    static func version(_ v: String?) -> [Int]? {
        guard let v, let m = v.trimmingCharacters(in: .whitespaces).wholeMatch(of: /v?(\d+)\.(\d+)\.(\d+).*/) else { return nil }
        return [Int(m.1) ?? 0, Int(m.2) ?? 0, Int(m.3) ?? 0]
    }

    /// Is `candidate` a newer release than `current`? False when either isn't a version.
    static func isNewer(_ candidate: String?, than current: String?) -> Bool {
        guard let a = version(candidate), let b = version(current) else { return false }
        for i in 0..<3 where a[i] != b[i] { return a[i] > b[i] }
        return false
    }
}
