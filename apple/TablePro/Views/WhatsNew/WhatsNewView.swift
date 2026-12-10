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
                        ForEach(Array(content.paragraphs.enumerated()), id: \.offset) { _, paragraph in
                            Text(paragraph)
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.horizontal, 32)
                .padding(.top, 8)
                .padding(.bottom, 20)
            }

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
        }
        .frame(minWidth: 420, idealWidth: 480, minHeight: 320, idealHeight: 380)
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

struct WhatsNewContent {
    let title: String
    let paragraphs: [AttributedString]

    static var changelogPointer: WhatsNewContent {
        WhatsNewContent(
            title: String(localized: "What's New"),
            paragraphs: [AttributedString(String(localized: "Release notes are on the changelog."))]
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
        var body: [AttributedString] = []

        for line in markdown.split(separator: "\n", omittingEmptySubsequences: false) {
            let text = line.trimmingCharacters(in: .whitespaces)
            if text.isEmpty { continue }
            if text.hasPrefix("# ") {
                title = String(text.dropFirst(2))
                continue
            }
            // Inline markdown only. A full document parse would collapse the lines into one
            // block, and each line here is its own point.
            if let attributed = try? AttributedString(
                markdown: text,
                options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)
            ) {
                body.append(attributed)
            } else {
                body.append(AttributedString(text))
            }
        }

        if body.isEmpty {
            body = changelogPointer.paragraphs
        }
        return WhatsNewContent(title: title, paragraphs: body)
    }
}
