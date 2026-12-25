//
//  TypePickerContentView.swift
//  TablePro
//

import SwiftUI

// The grid's type popover: a system list the search field moves through with the arrow keys, the column's type
// checked, and free entry kept (Return with no row selected sets what is typed).
struct TypePickerContentView: View {
    let heading: PopoverEditorHeading
    let databaseType: DatabaseType
    let currentValue: String
    // Already spelled the way a column definition names them, and listed first.
    var userDefinedTypes: [String] = []
    let onCommit: (String) -> Void
    let onDismiss: () -> Void

    @State private var searchText = ""
    @State private var selection: TypeRow.ID?

    struct TypeRow: Identifiable, Equatable {
        let group: String
        let type: String

        var id: String { "\(group)\u{1F}\(type)" }
    }

    private var suggestions: TypeSuggestions {
        TypeSuggestions(
            engine: PluginManager.shared.columnTypesByCategory(for: databaseType),
            userDefined: userDefinedTypes
        )
        .filtered(searchText)
    }

    private var sections: [ChooserSection<TypeRow>] {
        suggestions.groups.map { group in
            ChooserSection(id: group.name, title: group.name, items: group.types.map { TypeRow(group: group.name, type: $0) })
        }
    }

    private var rows: [TypeRow] { sections.flatMap(\.items) }

    var body: some View {
        PopoverEditorShell(
            heading,
            actions: PopoverEditorActions(canDone: canCommit, onCancel: onDismiss, onDone: commit)
        ) {
            EmptyView()
        } content: {
            VStack(spacing: 8) {
                NativeSearchField(
                    text: $searchText,
                    placeholder: String(localized: "Search or Type a Type"),
                    onMoveUp: { move(by: -1) },
                    onMoveDown: { move(by: 1) },
                    onSubmit: commit,
                    focusOnAppear: true,
                    accessibilityIdentifier: "type-picker-search"
                )
                if rows.isEmpty {
                    Text(String(format: String(localized: "Press Return to use \u{201C}%@\u{201D}."), searchText))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    ChooserList(
                        sections: sections,
                        selection: $selection,
                        accessibilityLabel: String(localized: "Types"),
                        search: searchText.count,
                        onCommit: { row in
                            onCommit(row.type)
                            onDismiss()
                        },
                        row: typeRow
                    )
                    .accessibilityIdentifier("type-picker-list")
                }
            }
        }
        .frame(width: 320)
        // The user-defined types arrive after the popover opens, so the current one is selected once it is listed.
        .task(id: rows.count) {
            guard selection == nil, searchText.isEmpty else { return }
            selection = rows.first { TypeSuggestions.isCurrent($0.type, current: currentValue) }?.id
        }
        .onChange(of: searchText) { _ in
            // Typing selects only an exact name, so Return keeps "varchar(50)" rather than the first match.
            selection = searchText.isEmpty
                ? rows.first { TypeSuggestions.isCurrent($0.type, current: currentValue) }?.id
                : rows.first { $0.type.caseInsensitiveCompare(searchText.trimmingCharacters(in: .whitespaces)) == .orderedSame }?.id
        }
    }

    private func typeRow(_ row: TypeRow) -> some View {
        let isCurrent = TypeSuggestions.isCurrent(row.type, current: currentValue)
        return HStack(spacing: 6) {
            Image(systemName: "checkmark")
                .opacity(isCurrent ? 1 : 0)
                .accessibilityHidden(true)
            Text(row.type)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isCurrent ? .isSelected : [])
    }

    private var canCommit: Bool {
        selection != nil || !searchText.trimmingCharacters(in: .whitespaces).isEmpty
    }

    private func move(by offset: Int) {
        let rows = rows
        guard !rows.isEmpty else { return }
        let index = rows.firstIndex { $0.id == selection } ?? (offset > 0 ? -1 : rows.count)
        selection = rows[min(max(index + offset, 0), rows.count - 1)].id
    }

    // The selected row, else the text as typed, so a type the list does not know is still set.
    private func commit() {
        let selected = selection.flatMap { id in rows.first { $0.id == id }?.type }
        guard let value = Self.committedValue(selected: selected, typed: searchText) else { return }
        onCommit(value)
        onDismiss()
    }

    static func committedValue(selected: String?, typed: String) -> String? {
        if let selected { return selected }
        let text = typed.trimmingCharacters(in: .whitespaces)
        return text.isEmpty ? nil : text
    }
}
