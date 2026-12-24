//
//  JoinBuilderSheet.swift
//  TablePro
//

import SwiftUI

internal struct JoinBuilderSheet: View {
    @Environment(\.dismiss) private var dismiss
    @StateObject internal var model: JoinBuilderViewModel
    internal let onOpen: (String) -> Void

    internal var body: some View {
        DialogScaffold(String(localized: "Build Join Query"), lead: model.scopeDescription) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } auxiliary: {
            statusText
        } actions: {
            Button(String(localized: "Cancel")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Open in New Tab")) {
                guard let sql = model.sql else { return }
                onOpen(sql)
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(model.sql == nil)
            .accessibilityIdentifier("join-builder-open")
        }
        .fittedSheet(minWidth: 860, idealWidth: 860, minHeight: 460, idealHeight: 620)
        .task { await model.loadIfNeeded() }
    }

    @ViewBuilder
    private var content: some View {
        switch model.loadState {
        case .loading:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Reading the tables…"))))
        case .failed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the Tables"),
                message: message,
                primary: PaneAction(String(localized: "Try Again")) { Task { await model.load() } }
            )))
        case .loaded:
            if model.graph.columnsByTable.isEmpty {
                UnavailableStateView {
                    Label(String(localized: "No Tables"), systemImage: "tray")
                } description: {
                    Text(String(localized: "This database reports no tables to join."))
                }
            } else {
                HStack(spacing: 0) {
                    JoinBuilderTableList(model: model)
                        .frame(width: 260)
                    Divider()
                    JoinBuilderDetails(model: model)
                        .frame(maxWidth: .infinity)
                }
            }
        }
    }

    @ViewBuilder
    private var statusText: some View {
        let crossJoined = model.crossJoinedTables
        if model.loadState == .loaded, model.draft.isEmpty {
            Text(String(localized: "Pick the tables to join. Their foreign keys become the join conditions."))
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(2)
        } else if !crossJoined.isEmpty {
            Text(String(
                format: String(localized: "No foreign key links %@ to the tables before it, so it is cross joined."),
                ListFormatter.localizedString(byJoining: crossJoined)
            ))
            .font(.callout)
            .foregroundStyle(.secondary)
            .lineLimit(2)
        }
    }
}

private struct JoinBuilderTableList: View {
    @ObservedObject var model: JoinBuilderViewModel

    var body: some View {
        VStack(spacing: 0) {
            NativeSearchField(
                text: $model.tableFilter,
                placeholder: String(localized: "Filter Tables"),
                controlSize: .small,
                accessibilityIdentifier: "join-builder-table-filter"
            )
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            Divider()
            List {
                ForEach(model.tableListRows, id: \.self) { row in
                    switch row {
                    case .table(let table):
                        tableRow(table)
                    case .column(let column):
                        columnRow(column)
                    }
                }
            }
            .listStyle(.inset)
            .accessibilityLabel(String(localized: "Tables"))
        }
    }

    private func tableRow(_ table: CatalogName) -> some View {
        Toggle(isOn: Binding(
            get: { model.isIncluded(table) },
            set: { model.setIncluded($0, table: table) }
        )) {
            Label(table.text, systemImage: model.kind(of: table).symbolName)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .toggleStyle(.checkbox)
        .accessibilityValue(model.kind(of: table).displayName)
        .accessibilityIdentifier("join-builder-table-\(table.text)")
    }

    private func columnRow(_ column: JoinColumnRef) -> some View {
        Toggle(isOn: Binding(
            get: { model.isSelected(column) },
            set: { model.setSelected($0, column: column) }
        )) {
            Text(column.column)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .toggleStyle(.checkbox)
        .padding(.leading, 22)
        .accessibilityLabel(String(format: String(localized: "%1$@ column of %2$@"), column.column, column.table.text))
    }
}

private struct JoinBuilderDetails: View {
    @ObservedObject var model: JoinBuilderViewModel

    var body: some View {
        Form {
            Section(String(localized: "Joins")) {
                if model.draft.isEmpty {
                    Text(String(localized: "No tables picked"))
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(Array(model.draft.tables.enumerated()), id: \.element.id) { index, table in
                        joinRow(index: index, table: table)
                    }
                }
            }
            Section(String(localized: "Filters")) {
                ForEach(model.draft.filters) { filter in
                    filterRow(filter)
                }
                Button(String(localized: "Add Filter")) { model.addFilter() }
                    .disabled(model.draft.isEmpty)
            }
            Section(String(localized: "SQL Preview")) {
                if let sql = model.sql {
                    CodeViewer(
                        sql,
                        databaseType: model.connection.type,
                        layout: .preview(maxLines: 10),
                        accessibilityIdentifier: "join-builder-sql"
                    )
                } else {
                    Text(String(localized: "Pick a table to see the query."))
                        .foregroundStyle(.secondary)
                        .accessibilityIdentifier("join-builder-sql-placeholder")
                }
            }
        }
        .formStyle(.grouped)
    }

    @ViewBuilder
    private func joinRow(index: Int, table: JoinQueryDraft.Table) -> some View {
        if index == 0 {
            LabeledContent(String(localized: "From"), value: table.name.text)
        } else {
            VStack(alignment: .leading, spacing: 6) {
                Picker(table.name.text, selection: Binding(
                    get: { table.kind },
                    set: { model.setKind($0, forTableAt: index) }
                )) {
                    ForEach(JoinKind.allCases) { kind in
                        Text(kind.displayName).tag(kind)
                    }
                }
                .disabled(table.condition == nil)
                Picker(String(localized: "On"), selection: Binding(
                    get: { table.condition },
                    set: { model.setCondition($0, forTableAt: index) }
                )) {
                    ForEach(model.candidates(forTableAt: index)) { relationship in
                        Text(model.conditionTitle(relationship)).tag(Optional(relationship))
                    }
                    Text(String(localized: "None (Cross Join)")).tag(JoinRelationship?.none)
                }
            }
        }
    }

    private func filterRow(_ filter: JoinFilter) -> some View {
        HStack(spacing: 8) {
            Picker(String(localized: "Column"), selection: Binding(
                get: { filter.column },
                set: { column in model.updateFilter(filter.id) { $0.column = column } }
            )) {
                ForEach(model.filterableColumns, id: \.self) { column in
                    Text(verbatim: "\(column.table).\(column.column)").tag(column)
                }
            }
            .labelsHidden()
            Menu {
                FilterOperatorChoices(
                    selection: Binding(
                        get: { filter.filterOperator },
                        set: { op in model.updateFilter(filter.id) { $0.filterOperator = op } }
                    ),
                    operators: FilterOperator.choices(
                        offeringRegex: PluginManager.shared.hostWritesRegexFilters(for: model.connection.type)
                    )
                )
            } label: {
                Text(filter.filterOperator.displayName)
                    .accessibilityLabel(String(localized: "Filter operator"))
            }
            .menuStyle(.button)
            .fixedSize()
            .accessibilityValue(filter.filterOperator.displayName)
            if filter.filterOperator.requiresValue {
                TextField(String(localized: "Value"), text: Binding(
                    get: { filter.value },
                    set: { value in model.updateFilter(filter.id) { $0.value = value } }
                ))
                .labelsHidden()
            }
            if filter.filterOperator.requiresSecondValue {
                TextField(String(localized: "Second value"), text: Binding(
                    get: { filter.secondValue },
                    set: { value in model.updateFilter(filter.id) { $0.secondValue = value } }
                ))
                .labelsHidden()
            }
            Button {
                model.removeFilter(filter.id)
            } label: {
                Image(systemName: "minus.circle")
                    .iconControlArea()
            }
            .buttonStyle(.borderless)
            .help(String(localized: "Remove Filter"))
            .accessibilityLabel(String(localized: "Remove Filter"))
        }
    }
}
