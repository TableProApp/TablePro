//
//  ColumnValueFilterPopover.swift
//  TablePro
//

import SwiftUI

struct ColumnValueFilterPopover: View {
    let columnName: String
    let loadedRowCount: Int
    // Why the picks can't be applied, where only some can; nil applies any pick.
    let refusal: ((ColumnValueFilter?) -> String?)?
    let onApply: (ColumnValueFilter?) -> Void
    let onCancel: () -> Void

    @State private var selection: ColumnValueFilterSelection

    init(
        columnName: String,
        values: [ColumnDistinctValue],
        loadedRowCount: Int,
        initialFilter: ColumnValueFilter?,
        refusal: ((ColumnValueFilter?) -> String?)? = nil,
        onApply: @escaping (ColumnValueFilter?) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.columnName = columnName
        self.loadedRowCount = loadedRowCount
        self.refusal = refusal
        self.onApply = onApply
        self.onCancel = onCancel
        _selection = State(initialValue: ColumnValueFilterSelection(values: values, initialFilter: initialFilter))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header
            CheckableObjectList(
                searchText: searchText,
                searchPrompt: String(localized: "Search values"),
                listLabel: String(localized: "Values"),
                items: selection.visibleValues,
                isChecked: { selection.isSelected($0) },
                setChecked: { value, isOn in selection.setSelected(isOn, for: value) },
                allChecked: selection.allVisibleSelectedState,
                toggleAll: { selection.toggleAllVisible() },
                count: { $0.count },
                summary: summary,
                focusesSearchOnAppear: true,
                onSubmit: { apply() },
                identifierPrefix: "value-filter"
            ) { value in
                Text(value.label)
                    .foregroundStyle(value.isNull ? Color.secondary : Color.primary)
            }
            footer
        }
        .padding()
        .frame(width: 280)
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(columnName)
                .font(.headline)
                .lineLimit(1)
                .truncationMode(.middle)
            Text("Values from ^[\(loadedRowCount) loaded row](inflect: true)")
                .font(.callout)
                .foregroundStyle(.secondary)
        }
    }

    private var summary: String {
        let shown = selection.values.filter { selection.isSelected($0) }.count
        return String.localizedStringWithFormat(String(localized: "Showing %1$lld of %2$lld values"), shown, selection.values.count)
    }

    private var refusalReason: String? {
        refusal?(selection.appliedFilter)
    }

    private var canApply: Bool {
        selection.canApply && refusalReason == nil
    }

    private var footer: some View {
        HStack {
            if let refusalReason {
                Text(refusalReason)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("value-filter-refusal")
            }
            Spacer()
            Button(role: .cancel) {
                onCancel()
            } label: {
                Text("Cancel")
            }
            .keyboardShortcut(.cancelAction)
            Button {
                apply()
            } label: {
                Text("Apply")
            }
            .keyboardShortcut(.defaultAction)
            .disabled(!canApply)
        }
    }

    private var searchText: Binding<String> {
        Binding(get: { selection.searchText }, set: { selection.setSearchText($0) })
    }

    // Return in the search field arrives here directly, so it obeys the rule that disables Apply.
    private func apply() {
        guard canApply else { return }
        onApply(selection.appliedFilter)
    }
}
