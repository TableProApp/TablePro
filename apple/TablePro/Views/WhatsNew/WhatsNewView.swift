import SwiftUI

struct WhatsNewView: View {
    private let content: WhatsNewContent
    private let onViewFullChangelog: () -> Void
    private let onDone: () -> Void

    init(
        content: WhatsNewContent = .load() ?? .changelogPointer,
        onViewFullChangelog: @escaping () -> Void,
        onDone: @escaping () -> Void
    ) {
        self.content = content
        self.onViewFullChangelog = onViewFullChangelog
        self.onDone = onDone
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(spacing: 20) {
                    header

                    VStack(alignment: .leading, spacing: 14) {
                        ForEach(Array(content.rows.enumerated()), id: \.offset) { _, row in
                            WhatsNewRowView(row: row)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.horizontal, 32)
                .padding(.top, 8)
                .padding(.bottom, 20)
            }
            .titlebarScrollClip()

            HStack(spacing: 12) {
                Button(String(localized: "View Full Changelog"), action: onViewFullChangelog)
                    .secondaryActionStyle()
                    .accessibilityIdentifier("whats-new-full-changelog")
                Spacer(minLength: 0)
                Button(action: onDone) {
                    Text(String(localized: "Done"))
                        .frame(minWidth: 96)
                }
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .accessibilityIdentifier("whats-new-done")
            }
            .heroControlSize()
            .padding(.horizontal, 20)
            .padding(.top, 12)
            .padding(.bottom, 20)
            .floatingBarBackground()
        }
        .frame(minWidth: 420, idealWidth: 480, minHeight: 348, idealHeight: 520)
    }

    // The window hides its drawn title, so this is the one title, and VoiceOver reads it as the heading.
    private var header: some View {
        VStack(spacing: 8) {
            Image(nsImage: NSApp.applicationIconImage)
                .resizable()
                .interpolation(.high)
                .frame(width: 64, height: 64)
                .accessibilityHidden(true)

            Text(Self.heading(for: content.title))
                .font(.title.bold())
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)
            Text(String(format: String(localized: "Version %@"), Bundle.main.displayVersion))
                .font(.subheadline)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
    }

    // The notes name the release ("TablePro 0.90.0"); the pointer shown without them is already a heading.
    static func heading(for title: String) -> String {
        guard title != WhatsNewContent.changelogPointer.title else { return title }
        return String(format: String(localized: "What's New in %@"), title)
    }
}

private struct WhatsNewRowView: View {
    let row: WhatsNewRow

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Image(systemName: row.availableSymbolName)
                .font(.title2)
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(.tint)
                .frame(width: 30)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 2) {
                if let title = row.title {
                    Text(title)
                        .font(.headline)
                    Text(row.detail)
                        .foregroundStyle(.secondary)
                } else {
                    Text(row.detail)
                }
            }
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }
}

// One line of the release's lead: `**Title.** One sentence. <!-- symbol: sf.name -->` (apple/RELEASING.md, Notes). A line
// without a title or a symbol, as older releases wrote them, still gets a row.
struct WhatsNewRow {
    static let defaultSymbolName = "sparkles"

    let symbolName: String
    let title: AttributedString?
    let detail: AttributedString

    init(line: String) {
        var text = line
        if let mark = text.firstMatch(of: #/\s*<!--\s*symbol:\s*([A-Za-z0-9.]+)\s*-->/#) {
            symbolName = String(mark.output.1)
            text.removeSubrange(mark.range)
        } else {
            symbolName = Self.defaultSymbolName
        }
        if let parts = text.wholeMatch(of: #/\*\*([^*]+)\.\*\*\s+(.+)/#) {
            title = Self.inlineMarkdown(String(parts.output.1))
            detail = Self.inlineMarkdown(String(parts.output.2))
        } else {
            title = nil
            detail = Self.inlineMarkdown(text)
        }
    }

    // An older macOS lacks the newest symbols, and the release notes may misspell one.
    var availableSymbolName: String {
        NSImage(systemSymbolName: symbolName, accessibilityDescription: nil) == nil ? Self.defaultSymbolName : symbolName
    }

    // Inline markdown only. A full document parse would collapse the lines into one block, and each line is its own row.
    private static func inlineMarkdown(_ text: String) -> AttributedString {
        (try? AttributedString(markdown: text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
            ?? AttributedString(text)
    }
}

struct WhatsNewContent {
    let title: String
    let rows: [WhatsNewRow]

    static var changelogPointer: WhatsNewContent {
        WhatsNewContent(
            title: String(localized: "What's New"),
            rows: [WhatsNewRow(line: String(localized: "Release notes are on the changelog."))]
        )
    }

    static func load(from bundle: Bundle = .main) -> WhatsNewContent? {
        guard let url = bundle.url(forResource: "WhatsNew", withExtension: "md"),
              let markdown = try? String(contentsOf: url, encoding: .utf8) else {
            return nil
        }
        return parse(markdown)
    }

    static func parse(_ markdown: String) -> WhatsNewContent {
        var title = String(localized: "What's New")
        var rows: [WhatsNewRow] = []

        for line in markdown.split(separator: "\n", omittingEmptySubsequences: false) {
            let text = line.trimmingCharacters(in: .whitespaces)
            if text.isEmpty { continue }
            if text.hasPrefix("# ") {
                title = String(text.dropFirst(2))
                continue
            }
            rows.append(WhatsNewRow(line: text))
        }

        if rows.isEmpty {
            rows = changelogPointer.rows
        }
        return WhatsNewContent(title: title, rows: rows)
    }
}
