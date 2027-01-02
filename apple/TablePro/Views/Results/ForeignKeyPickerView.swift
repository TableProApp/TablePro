//
//  ForeignKeyPickerView.swift
//  TablePro
//
//  The value picker a foreign key cell opens instead of the plain text editor.
//

import os
import SwiftUI
import TableProPluginKit

struct ForeignKeyPickerView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let scope: DatabaseScope
    let databaseType: DatabaseType
    let fkInfo: ForeignKeyInfo
    let currentValue: String?
    let isNullable: Bool
    let onCommit: (String?) -> Void
    let onDismiss: () -> Void

    @State private var searchText = ""
    @State private var columns: [ForeignKeyLookupColumn] = []
    @State private var labelChoice: ForeignKeyLabelChoice = .unset
    @State private var rows: [ForeignKeyLookupService.Row] = []
    @State private var isLoading = true
    @State private var hasLoadedColumns = false
    @State private var hasSearched = false
    @State private var termIsNotSearchable = false
    @State private var failure: ForeignKeyReadFailure?
    @State private var attempt = 0
    @State private var selection: ForeignKeyPickerEntry.ID?

    private static let logger = Logger(subsystem: "com.TablePro", category: "ForeignKeyPicker")
    private static let searchDebounce = Duration.milliseconds(200)
    private static let listHeight: CGFloat = 220

    var body: some View {
        picker
            .frame(width: 360)
        .task(id: attempt) {
            await loadColumns()
        }
        .task(id: SearchKey(term: searchText, labels: labelColumnNames, isReady: hasLoadedColumns)) {
            await runSearch()
        }
    }

    // The referenced table heads it; the list is the system's, so its selection, keys and contrast are AppKit's.
    private var picker: some View {
        PopoverEditorShell(
            PopoverEditorHeading(
                column: referencedTableDisplay,
                detail: "\(fkInfo.column) → \(fkInfo.referencedColumn)"
            )
        ) {
            if isLoading {
                ProgressView()
                    .controlSize(.small)
            }
        } content: {
            VStack(alignment: .leading, spacing: 10) {
                searchField
                content
                footer
            }
        }
    }

    // MARK: - Header

    // An engine with schemas qualifies by schema as it always has. One without has no schema to
    // show, and naming the referenced database only says something when it is not the database the
    // reader is already looking at: every MySQL reference carries one, so spelling it out
    // unconditionally put `shop.users` in front of someone browsing `shop`.
    private var referencedTableDisplay: String {
        let target = targetScope
        if let schema = target.schema {
            return "\(schema).\(fkInfo.referencedTable)"
        }
        guard target.database != scope.database, !target.database.isEmpty else {
            return fkInfo.referencedTable
        }
        return "\(target.database).\(fkInfo.referencedTable)"
    }

    private var targetScope: DatabaseScope {
        ForeignKeyLookupService.targetScope(from: scope, databaseType: databaseType, reference: fkInfo)
    }

    private var referencedTableScope: TableScope {
        ForeignKeyLookupService.tableScope(from: scope, databaseType: databaseType, reference: fkInfo)
    }

    // MARK: - Search

    private var searchField: some View {
        NativeSearchField(
            text: $searchText,
            placeholder: String(format: String(localized: "Search %@"), fkInfo.referencedTable),
            onMoveUp: { moveSelection(by: -1) },
            onMoveDown: { moveSelection(by: 1) },
            onSubmit: commitSelection,
            focusOnAppear: true,
            accessibilityIdentifier: "fk-picker-search"
        )
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        if let failure {
            ForeignKeyReadFailureView(failure: failure, onRetry: retry)
                .frame(minHeight: Self.listHeight)
                .fixedSize(horizontal: false, vertical: true)
        } else if entries.isEmpty {
            emptyState
        } else {
            entryList
        }
    }

    // A term no selected column can hold is not a term that matched nothing. Reporting the two the
    // same way made a picker on a numeric key with a numeric label answer "No matching rows" to
    // every word while still answering a number, which reads as a search that half works.
    // A search in flight outranks both, because the answer belongs to the term that produced it:
    // clearing an unsearchable term left "No text column to search" standing over the full list
    // it was already fetching.
    @ViewBuilder
    private var emptyState: some View {
        Group {
            if isLoading {
                Text("Loading rows…")
            } else if termIsNotSearchable {
                Text("No text column to search")
            } else {
                Text("No matching rows")
            }
        }
        .foregroundStyle(.secondary)
        .font(.callout)
        .frame(maxWidth: .infinity, alignment: .center)
        .frame(height: Self.listHeight)
    }

    private var entryList: some View {
        ScrollViewReader { proxy in
            List(entries, selection: $selection) { entry in
                row(for: entry)
                    .contentShape(Rectangle())
                    .onTapGesture { commit(entry) }
                    .accessibilityElement(children: .contain)
                    .accessibilityAddTraits(.isButton)
                    .accessibilityAction { commit(entry) }
            }
            .listStyle(.bordered(alternatesRowBackgrounds: false))
            .accessibilityLabel(referencedTableDisplay)
            .frame(height: Self.listHeight)
            .onChange(of: selection) { newValue in
                guard let newValue else { return }
                proxy.scrollTo(newValue)
            }
        }
    }

    // The key is the stored value, so it wears the Data Grid Font as in the cell it fills; the label
    // is there to be read, so it is body text.
    @ViewBuilder
    private func row(for entry: ForeignKeyPickerEntry) -> some View {
        switch entry {
        case .literal(let text):
            HStack(spacing: 8) {
                Image(systemName: "square.and.pencil")
                    .foregroundStyle(.secondary)
                Text(String(format: String(localized: "Use “%@”"), text))
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        case .row(let row):
            HStack(spacing: 8) {
                Image(systemName: "checkmark")
                    .foregroundStyle(.secondary)
                    .opacity(row.key == currentValue ? 1 : 0)
                Text(row.key)
                    .font(themeEngine.valueFontSwiftUI)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                if let label = ForeignKeyLabelText.joined(row.labels) {
                    Text(label)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                Spacer(minLength: 0)
            }
        }
    }

    // MARK: - Footer

    // Display picks the columns shown beside each key: a pull-down with a checkmark on each shown column.
    private var footer: some View {
        DialogFooter {
            Menu {
                ForEach(selectableColumns, id: \.name) { column in
                    Toggle(column.name, isOn: Binding(
                        get: { labelColumnNames.contains(column.name) },
                        set: { _ in toggleLabelColumn(column.name) }
                    ))
                }
                Divider()
                Button(String(localized: "Show Only Keys")) {
                    applyLabelChoice(ForeignKeyLabelChoice(columnNames: []))
                }
            } label: {
                Text(String(format: String(localized: "Display: %@"), labelSummary))
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            .fixedSize(horizontal: false, vertical: true)
            .disabled(selectableColumns.isEmpty)
            .help(String(localized: "Choose the columns shown beside each key"))
            .accessibilityIdentifier("fk-picker-label")
        } actions: {
            if isCapped {
                Text(String(format: String(localized: "First %d"), ForeignKeyLookupQuery.rowLimit))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                    .layoutPriority(1)
            }
            if isNullable {
                Button(String(localized: "Set NULL")) {
                    onCommit(nil)
                    onDismiss()
                }
                .secondaryActionStyle()
                .layoutPriority(1)
                .accessibilityIdentifier("fk-picker-set-null")
            }
        }
    }

    private var isCapped: Bool {
        rows.count >= ForeignKeyLookupQuery.rowLimit
    }

    private var labelSummary: String {
        let names = labelColumnNames
        guard !names.isEmpty else { return String(localized: "None") }
        return names.joined(separator: ForeignKeyLabelText.separator)
    }

    // MARK: - Label columns

    private var selectableColumns: [ForeignKeyLookupColumn] {
        ForeignKeyLabelColumn.selectable(columns, keyColumn: fkInfo.referencedColumn)
    }

    private var labelColumns: [ForeignKeyLookupColumn] {
        ForeignKeyLabelColumn.resolve(
            columns: columns,
            keyColumn: fkInfo.referencedColumn,
            choice: labelChoice
        )
    }

    private var labelColumnNames: [String] {
        labelColumns.map(\.name)
    }

    // Toggling starts from what is on screen, so the first tick over a heuristic label keeps that
    // label rather than replacing it, and clearing the last one is remembered as **None** rather
    // than as no answer: storing it as absence let the heuristic pick a label again on the next
    // open.
    private func toggleLabelColumn(_ name: String) {
        var names = labelColumnNames
        if let index = names.firstIndex(of: name) {
            names.remove(at: index)
        } else {
            names.append(name)
        }
        applyLabelChoice(ForeignKeyLabelChoice(columnNames: names))
    }

    private func applyLabelChoice(_ choice: ForeignKeyLabelChoice) {
        labelChoice = choice
        ForeignKeyLabelColumnStore.shared.setLabelChoice(choice, for: referencedTableScope)
    }

    // MARK: - Entries

    private var keyColumn: ForeignKeyLookupColumn? {
        columns.first { $0.name == fkInfo.referencedColumn }
    }

    private var entries: [ForeignKeyPickerEntry] {
        ForeignKeyPickerEntry.build(rows: rows, term: searchText, keyType: keyColumn?.type)
    }

    // Return commits whatever the list has selected, which `defaultSelection` puts on the matching
    // row, and on the typed term only when that row was not found and the term could be a key. A selection
    // belongs to the results it was computed from, so typing drops it before the debounce even
    // starts: `Return` during an in-flight search must never commit the row the last one found.
    // The fallback covers a term that matched nothing at all, and applies the same rule: a word on
    // a numeric key is a search that failed, not a value to write.
    private func commitSelection() {
        if let selection, let entry = entries.first(where: { $0.id == selection }) {
            commit(entry)
            return
        }
        let term = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !term.isEmpty,
              ForeignKeyPickerEntry.acceptsTypedKey(term, keyType: keyColumn?.type) else { return }
        onCommit(term)
        onDismiss()
    }

    private func commit(_ entry: ForeignKeyPickerEntry) {
        onCommit(entry.committedValue)
        onDismiss()
    }

    private func moveSelection(by offset: Int) {
        let available = entries
        guard !available.isEmpty else { return }
        guard let selection, let index = available.firstIndex(where: { $0.id == selection }) else {
            self.selection = offset > 0 ? available.first?.id : available.last?.id
            return
        }
        let target = index + offset
        guard available.indices.contains(target) else { return }
        self.selection = available[target].id
    }

    // MARK: - Loading

    // The columns are read again too, since a missing key column is one of the failures. The search waits for them.
    private func retry() {
        failure = nil
        isLoading = true
        hasLoadedColumns = false
        attempt += 1
    }

    private func loadColumns() async {
        do {
            let fetched = try await ForeignKeyLookupService.referencedColumns(
                in: scope, databaseType: databaseType, reference: fkInfo
            )
            guard !Task.isCancelled else { return }
            labelChoice = ForeignKeyLabelColumnStore.shared.labelChoice(for: referencedTableScope)
            columns = fetched
            hasLoadedColumns = true
        } catch {
            guard !Task.isCancelled else { return }
            Self.logger.error("Referenced column read failed: \(error.localizedDescription)")
            isLoading = false
            failure = ForeignKeyReadFailure(table: fkInfo.referencedTable, error: error)
        }
    }

    private func runSearch() async {
        guard hasLoadedColumns else { return }
        guard let key = keyColumn else {
            isLoading = false
            hasSearched = true
            failure = ForeignKeyReadFailure(
                table: fkInfo.referencedTable,
                message: String(
                    format: String(localized: "%@ has no column named %@"),
                    referencedTableDisplay,
                    fkInfo.referencedColumn
                )
            )
            return
        }

        selection = nil
        isLoading = true
        termIsNotSearchable = false
        failure = nil
        var keyWasChecked = false

        if hasSearched {
            try? await Task.sleep(for: Self.searchDebounce)
            guard !Task.isCancelled else { return }
        }

        do {
            let outcome = try await ForeignKeyLookupService.search(
                in: scope,
                databaseType: databaseType,
                reference: fkInfo,
                key: key,
                labels: labelColumns,
                term: searchText
            )
            guard !Task.isCancelled else { return }
            switch outcome {
            case .rows(let found, let checked):
                rows = found
                keyWasChecked = checked
            case .termNotSearchable:
                rows = []
                termIsNotSearchable = true
            }
        } catch {
            guard !Task.isCancelled else { return }
            Self.logger.error("Foreign key row search failed: \(error.localizedDescription)")
            rows = []
            failure = ForeignKeyReadFailure(table: fkInfo.referencedTable, error: error)
        }
        isLoading = false
        hasSearched = true
        selection = ForeignKeyPickerEntry.defaultSelection(
            in: entries,
            term: searchText,
            currentValue: currentValue,
            keyWasChecked: keyWasChecked
        )
    }
}

private struct SearchKey: Equatable {
    let term: String
    let labels: [String]
    let isReady: Bool
}
