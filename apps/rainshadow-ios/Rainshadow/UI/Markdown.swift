import SwiftUI

/// Chat markdown, line-oriented like the other clients (GUI.md §3, rainshadow_commands::markdown):
/// `**bold**`, `*italic*`, `~~strike~~`, `` `code` ``, fenced code, `> ` quotes, `-`/`1.`
/// lists, `#`–`###` headings, links. Links are never opened or fetched (that would leak
/// metadata): they're coloured, and a label that differs from its URL shows the URL after it.
struct MarkdownText: View {
    let text: String

    var body: some View {
        let blocks = Self.blocks(text)
        if blocks.count == 1, case .para(let s) = blocks[0] {
            Self.inline(s)
        } else {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(blocks.enumerated()), id: \.offset) { _, b in block(b) }
            }
        }
    }

    enum Block {
        case para(String), code(String), quote(String), item(String, String), heading(Int, String)
    }

    @ViewBuilder private func block(_ b: Block) -> some View {
        switch b {
        case .para(let s):
            Self.inline(s)
        case .code(let s):
            Text(s)
                .font(.callout.monospaced())
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 8).fill(Theme.sunk))
        case .quote(let s):
            HStack(spacing: 8) {
                Rectangle().fill(Theme.faint).frame(width: 3)
                Self.inline(s).foregroundStyle(Theme.dim)
            }
        case .item(let bullet, let s):
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(bullet).foregroundStyle(Theme.muted)
                Self.inline(s)
            }
        case .heading(let level, let s):
            Self.inline(s).font(level == 1 ? .title3.weight(.bold) : level == 2 ? .headline : .subheadline.weight(.semibold))
        }
    }

    static func blocks(_ text: String) -> [Block] {
        var out: [Block] = []
        var code: [String]? = nil
        for raw in text.components(separatedBy: "\n") {
            let line = String(raw)
            if line.hasPrefix("```") {
                if let c = code {
                    out.append(.code(c.joined(separator: "\n")))
                    code = nil
                } else if line.count > 6, line.hasSuffix("```") {   // "```ls -la```" on one line
                    out.append(.code(String(line.dropFirst(3).dropLast(3))))
                } else {
                    code = []   // the info string after ``` is ignored
                }
                continue
            }
            if code != nil { code!.append(line); continue }
            if line.hasPrefix("> ") { out.append(.quote(String(line.dropFirst(2)))) }
            else if line.hasPrefix("- ") || line.hasPrefix("* ") { out.append(.item("•", String(line.dropFirst(2)))) }
            else if let n = numbered(line) { out.append(.item("\(n.0).", n.1)) }
            else if line.hasPrefix("### ") { out.append(.heading(3, String(line.dropFirst(4)))) }
            else if line.hasPrefix("## ") { out.append(.heading(2, String(line.dropFirst(3)))) }
            else if line.hasPrefix("# ") { out.append(.heading(1, String(line.dropFirst(2)))) }
            else { out.append(.para(line)) }
        }
        if let c = code { out.append(.code(c.joined(separator: "\n"))) }   // unterminated fence
        return out
    }

    /// `12. text` → ("12", "text").
    private static func numbered(_ line: String) -> (String, String)? {
        let digits = line.prefix { $0.isASCII && $0.isNumber }
        guard (1...3).contains(digits.count) else { return nil }
        let rest = line.dropFirst(digits.count)
        guard rest.hasPrefix(". ") else { return nil }
        return (String(digits), String(rest.dropFirst(2)))
    }

    /// Inline markdown with every link defanged: no tap target, URL visible.
    static func inline(_ s: String) -> Text {
        let opts = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace,
                                                           failurePolicy: .returnPartiallyParsedIfPossible)
        guard var a = try? AttributedString(markdown: s, options: opts) else { return Text(s) }
        // Walk runs back to front so inserting URLs doesn't shift ranges still to visit.
        for run in a.runs.reversed() {
            guard let url = run.link else { continue }
            let label = String(a[run.range].characters)
            a[run.range].link = nil
            a[run.range].foregroundColor = Theme.link
            a[run.range].underlineStyle = .single
            let u = url.absoluteString
            if label != u && label != u.replacingOccurrences(of: "mailto:", with: "") {
                var suffix = AttributedString(" (\(u))")
                suffix.foregroundColor = Theme.muted
                a.insert(suffix, at: run.range.upperBound)
            }
        }
        for run in a.runs {
            if let intent = run.inlinePresentationIntent, intent.contains(.code) {
                a[run.range].font = .callout.monospaced()
                a[run.range].backgroundColor = Theme.sunk
            }
        }
        return Text(a)
    }
}
