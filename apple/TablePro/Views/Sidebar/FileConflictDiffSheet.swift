import SwiftUI
import TableProTheme

internal struct FileConflictDiffSheet: View {
    let fileName: String
    let mineContent: String
    let diskContent: String
    let onKeepMine: () -> Void
    let onReload: () -> Void
    let onCancel: () -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var presentation: FileConflictPresentation?

    // Both choices drop one version, so neither takes Return (D-28), and neither side is drawn as deleted or added:
    // a line that differs carries the grid's changed-row tint on both sides.
    var body: some View {
        DialogScaffold(
            String(format: String(localized: "“%@” Changed on Disk"), fileName),
            lead: lead
        ) {
            diffBody
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } actions: {
            Button(String(localized: "Cancel")) {
                onCancel()
                dismiss()
            }
            .keyboardShortcut(.cancelAction)
            .secondaryActionStyle()
            Button(String(localized: "Reload from Disk")) {
                onReload()
                dismiss()
            }
            .secondaryActionStyle()
            .accessibilityIdentifier("file-conflict-reload")
            Button(String(localized: "Keep My Changes")) {
                onKeepMine()
                dismiss()
            }
            .secondaryActionStyle()
            .accessibilityIdentifier("file-conflict-keep-mine")
        }
        .fittedSheet(minWidth: 600, idealWidth: 760, minHeight: 400, idealHeight: 540)
        .task {
            presentation = await FileConflictPresentation.load(mine: mineContent, disk: diskContent)
        }
    }

    private var lead: String {
        presentation?.showsLineDiff == false
            ? String(localized: "It changed since you opened it, and too many lines differ to compare them line by line.")
            : String(localized: "It changed since you opened it. Choose which version to keep.")
    }

    @ViewBuilder
    private var diffBody: some View {
        if let presentation {
            HSplitView {
                DiffColumnView(title: String(localized: "Your Version"), rows: presentation.mineRows)
                    .frame(minWidth: 200)
                DiffColumnView(title: String(localized: "On Disk"), rows: presentation.diskRows)
                    .frame(minWidth: 200)
            }
        } else {
            StatePane(.loading(PaneState.Loading(title: String(localized: "Comparing…"))))
        }
    }
}

private struct DiffColumnView: View {
    let title: String
    let rows: [FileConflictRow]

    @ObservedObject private var themeEngine = ThemeEngine.shared
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(title)
                .font(.caption.weight(.medium))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .themeBackground(.editorBackground, native: Color(nsColor: .controlBackgroundColor))

            Divider()

            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(rows) { row in
                        HStack(alignment: .top, spacing: 8) {
                            Text(verbatim: "\(row.id + 1)")
                                .font(.caption2.monospaced())
                                .themeForeground(.editorLineNumber, native: .secondary)
                                .frame(width: 32, alignment: .trailing)

                            Text(row.text ?? " ")
                                .font(Font(themeEngine.editorFonts.font(for: .body)))
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 1)
                        .background(row.highlight.tint(engine: themeEngine, contrast: contrast))
                    }
                }
            }
            .themeBackground(.editorBackground, native: Color(nsColor: .textBackgroundColor))
        }
    }
}

internal extension FileConflictRowHighlight {
    // A line only one side has is a change on that side, not a deletion on one and an insertion on the other.
    var lineKind: RowDiffKind? {
        switch self {
        case .removed, .added: return .update
        case .plain, .filler: return nil
        }
    }

    // Unset, the grid's own changed-row color: this sheet drew red and green before, so the default changed on purpose.
    @MainActor
    func tint(engine: ThemeEngine, contrast: ColorSchemeContrast) -> Color {
        guard let lineKind else { return self == .filler ? .gray.opacity(0.06) : .clear }
        return CompareStatusStyle.lineTint(
            for: lineKind,
            native: Color(nsColor: NativeThemeColors.modifiedRow),
            engine: engine,
            contrast: contrast
        )
    }
}
