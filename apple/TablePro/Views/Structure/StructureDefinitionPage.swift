//
//  StructureDefinitionPage.swift
//  TablePro
//

import SwiftUI

// One kind of definition on its own page: the filter, a full-height grid, and add and remove beneath it. The
// selected definition's full form is in the inspector.
struct StructureDefinitionPage: View {
    let section: StructureSection
    @ObservedObject var editor: StructureDefinitionEditor
    let loadState: StructureLoadState
    var isLoading = false
    var notes: [StructureSectionNote] = []
    var onRetry: @MainActor () -> Void = {}

    var body: some View {
        StructureSectionPage(
            section: section,
            editor: editor,
            model: editor.adapter(for: section).model,
            failure: loadState.failure(StructureLoadState.Item(section)),
            hasData: editor.context.isCreatingTable || loadState.hasData(StructureLoadState.Item(section)),
            isLoading: isLoading,
            notes: notes,
            onRetry: onRetry
        )
        .id(section)
    }
}

struct StructureSectionNote: Equatable, Identifiable {
    let systemImage: String
    let text: String
    let identifier: String

    var id: String { identifier }
}

private struct StructureSectionPage: View {
    let section: StructureSection
    @ObservedObject var editor: StructureDefinitionEditor
    @ObservedObject var model: DataGridModel
    let failure: String?
    let hasData: Bool
    let isLoading: Bool
    let notes: [StructureSectionNote]
    let onRetry: @MainActor () -> Void

    private var adapter: StructureSectionAdapter { editor.adapter(for: section) }

    var body: some View {
        VStack(spacing: 0) {
            filterBar
            Divider()
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            if !notes.isEmpty, hasData {
                notesView
            }
            if hasData || failure == nil {
                footer
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("structure-section-\(section.rawValue)")
    }

    private var filterBar: some View {
        HStack(spacing: 8) {
            NativeSearchField(
                text: $editor.searchText,
                placeholder: String(localized: "Filter"),
                accessibilityIdentifier: "structure-filter"
            )
            if hasData, !isLoading {
                Text(StructureSectionWording.count(editor.count(of: section), of: section))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                    .lineLimit(1)
                    .fixedSize()
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
    }

    @ViewBuilder
    private var content: some View {
        if isLoading {
            StatePane(.loading(PaneState.Loading(title: StructureSectionWording.loading(section))))
                .gridStandInBackground()
        } else if let failure, !hasData {
            StatePane(.failed(PaneState.Failure(
                title: StructureSectionWording.failed(section),
                message: failure,
                primary: PaneAction(String(localized: "Try Again"), identifier: "structure-retry", perform: onRetry)
            )))
            .gridStandInBackground()
        } else {
            VStack(spacing: 0) {
                if let failure {
                    failureRow(failure)
                    Divider()
                }
                if adapter.visibleRowCount > 0 {
                    DataGridView(model: model)
                } else {
                    StatePane(emptyState)
                        .gridStandInBackground()
                }
            }
        }
    }

    private var emptyState: PaneState {
        if !editor.filterText.isEmpty {
            return .empty(PaneState.Empty(
                title: String(localized: "No Matches"),
                message: String(format: String(localized: "Nothing here matches \u{201C}%@\u{201D}."), editor.filterText),
                systemImage: "line.3.horizontal.decrease.circle",
                primary: PaneAction(String(localized: "Clear Filter"), identifier: "structure-clear-filter") {
                    editor.searchText = ""
                }
            ))
        }
        let labels = StructureFooterPolicy.labels(for: section)
        return .empty(PaneState.Empty(
            title: StructureSectionWording.empty(section),
            message: nil,
            systemImage: StructureSectionWording.symbol(section),
            primary: editor.canAdd(section)
                ? PaneAction(labels.add, identifier: "structure-\(section.rawValue)-add-first") { editor.add(section) }
                : nil
        ))
    }

    private var notesView: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(notes) { note in
                Label(note.text, systemImage: note.systemImage)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier(note.identifier)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
    }

    private func failureRow(_ message: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.triangle")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Text(message)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            Spacer(minLength: 0)
            Button(String(localized: "Try Again"), action: onRetry)
                .controlSize(.small)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
    }

    private var footer: some View {
        let labels = StructureFooterPolicy.labels(for: section)
        let reason = editor.refusal(adding: section)
        return ListBar {
            AddRemoveControlGroup(
                addLabel: labels.add,
                removeLabel: labels.remove,
                canAdd: editor.canAdd(section),
                canRemove: editor.canRemoveSelection(in: section),
                addHelp: reason,
                removeHelp: reason,
                addIdentifier: "structure-\(section.rawValue)-add",
                removeIdentifier: "structure-\(section.rawValue)-remove",
                onAdd: { editor.add(section) },
                onRemove: { editor.removeSelection(in: section) }
            )
        }
    }
}

// What each section's page says, kept apart so the wording is testable.
enum StructureSectionWording {
    static func empty(_ section: StructureSection) -> String {
        switch section {
        case .columns: String(localized: "No Columns")
        case .indexes: String(localized: "No Indexes")
        case .foreignKeys: String(localized: "No Foreign Keys")
        case .checkConstraints: String(localized: "No Check Constraints")
        }
    }

    static func loading(_ section: StructureSection) -> String {
        switch section {
        case .columns: String(localized: "Loading columns")
        case .indexes: String(localized: "Loading indexes")
        case .foreignKeys: String(localized: "Loading foreign keys")
        case .checkConstraints: String(localized: "Loading check constraints")
        }
    }

    static func failed(_ section: StructureSection) -> String {
        switch section {
        case .columns: String(localized: "Couldn't Read the Columns")
        case .indexes: String(localized: "Couldn't Read the Indexes")
        case .foreignKeys: String(localized: "Couldn't Read the Foreign Keys")
        case .checkConstraints: String(localized: "Couldn't Read the Check Constraints")
        }
    }

    static func symbol(_ section: StructureSection) -> String {
        switch section {
        case .columns: "tablecells"
        case .indexes: "list.number"
        case .foreignKeys: "link"
        case .checkConstraints: "checkmark.shield"
        }
    }

    // Explicit keys: `String(localized:)` ignores inflection markup in a string built in code.
    static func count(_ count: Int, of section: StructureSection) -> String {
        switch (section, count) {
        case (.columns, 1): String(localized: "1 column")
        case (.columns, _): String(format: String(localized: "%lld columns"), Int64(count))
        case (.indexes, 1): String(localized: "1 index")
        case (.indexes, _): String(format: String(localized: "%lld indexes"), Int64(count))
        case (.foreignKeys, 1): String(localized: "1 foreign key")
        case (.foreignKeys, _): String(format: String(localized: "%lld foreign keys"), Int64(count))
        case (.checkConstraints, 1): String(localized: "1 check constraint")
        case (.checkConstraints, _): String(format: String(localized: "%lld check constraints"), Int64(count))
        }
    }
}
