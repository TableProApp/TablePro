//
//  VersionHistoryChangesView.swift
//  TablePro
//

import AppKit
import SwiftUI

internal struct VersionHistoryChangesView: View {
    let detail: VersionHistoryDetail
    let layout: TextDiffLayout
    let databaseType: DatabaseType
    let exportFileName: String

    @ObservedObject private var themeEngine = ThemeEngine.shared
    @State private var highlighted: Highlights?

    var body: some View {
        if let comparison = detail.comparison {
            switch comparison.outcome {
            case .identical:
                UnavailableStateView(
                    String(localized: "No Changes"),
                    systemImage: "equal.circle",
                    description: Text(String(
                        format: String(localized: "This version matches %@."),
                        VersionHistoryFormatting.shortLabel(for: detail.entry.isCurrent ? comparison.older : comparison.newer)
                    ))
                )
            case .tooLarge:
                VStack(spacing: 0) {
                    Text("This version is too large to compare. Showing its content instead.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 6)
                    Divider()
                    VersionHistoryContentView(
                        content: detail.content,
                        databaseType: databaseType,
                        exportFileName: exportFileName
                    )
                }
            case .differs(let pairs):
                let key = HighlightKey(pairs: pairs, revision: themeEngine.change.revision)
                ScrollView {
                    TextDiffView(
                        pairs: pairs,
                        beforeLabel: VersionHistoryFormatting.shortLabel(for: comparison.older),
                        afterLabel: VersionHistoryFormatting.shortLabel(for: comparison.newer),
                        layout: layout,
                        textStyle: Self.textStyle,
                        // Lines colored for another theme or font would mix families with the plain ones.
                        highlightedLines: highlighted?.key == key ? highlighted?.lines ?? [:] : [:]
                    )
                    .padding(12)
                }
                .accessibilityIdentifier("version-history-diff")
                .task(id: key) {
                    let lines = await Self.highlight(pairs, databaseType: databaseType)
                    guard !Task.isCancelled else { return }
                    highlighted = Highlights(key: key, lines: lines)
                }
            }
        } else {
            UnavailableStateView(
                String(localized: "No Earlier Version"),
                systemImage: "clock",
                description: Text("There is nothing earlier to compare this version with.")
            )
        }
    }

    private static let textStyle: NSFont.TextStyle = .body

    private struct HighlightKey: Equatable {
        let pairs: [DiffPair]
        let revision: Int
    }

    private struct Highlights {
        let key: HighlightKey
        let lines: [String: AttributedString]
    }

    // Each distinct line once, in the editor's grammar and theme, as the editor would color it.
    private static func highlight(_ pairs: [DiffPair], databaseType: DatabaseType) async -> [String: AttributedString] {
        let language = PluginManager.shared.editorLanguage(for: databaseType).treeSitterLanguage
        let theme = ThemeEngine.shared.makeEditorTheme()
        // The diff's own font, or a bold keyword run draws in another family than the line around it.
        let font = ThemeEngine.shared.editorFonts.font(for: textStyle)
        var lines = Set<String>()
        for pair in pairs {
            if let before = pair.before { lines.insert(before) }
            if let after = pair.after { lines.insert(after) }
        }
        var result: [String: AttributedString] = [:]
        for line in lines where !line.isEmpty {
            result[line] = await CodeBlockHighlighter.highlight(line, language: language, font: font, theme: theme)
        }
        return result
    }
}
