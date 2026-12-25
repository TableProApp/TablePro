//
//  TableTransferListView.swift
//  TablePro
//

import SwiftUI

// The tables whose rows go into existing ones, each with how its columns pair on the target.
internal struct TableTransferListView: View {
    @ObservedObject internal var transfer: TableTransferSession

    internal var body: some View {
        list
            .padding([.leading, .top])
            .frame(maxHeight: .infinity, alignment: .top)
    }

    @ViewBuilder
    private var list: some View {
        if transfer.isLoadingTables {
            CopySourceStates.loading
        } else if let message = transfer.tableListError {
            CopySourceStates.failed(message) { Task { await transfer.loadTables() } }
        } else if transfer.tables.isEmpty {
            CopySourceStates.empty(String(localized: "This database reports no tables."))
        } else {
            CheckableObjectList(
                searchText: $transfer.searchText,
                searchPrompt: String(localized: "Search"),
                listLabel: String(localized: "Tables"),
                items: transfer.filteredTables,
                isChecked: { $0.isSelected },
                setChecked: { table, isTicked in
                    transfer.setTicked(table, isTicked)
                    Task { await transfer.loadColumns() }
                },
                allChecked: transfer.allShownTicked,
                toggleAll: {
                    transfer.toggleAllShown()
                    Task { await transfer.loadColumns() }
                },
                summary: transfer.selectionSummary,
                visibleRows: 12,
                identifierPrefix: "copy-rows"
            ) { table in
                Label {
                    Text(table.name)
                } icon: {
                    Image(systemName: ObjectKind.table.symbolName)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
            } accessory: { table in
                if table.isSelected {
                    HStack(spacing: 6) {
                        matchSummary(for: table.name)
                    }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("copy-rows-list")
        }
    }

    // A table whose columns match nothing is called out here rather than failing on its first batch.
    @ViewBuilder
    private func matchSummary(for table: String) -> some View {
        switch transfer.match(for: table) {
        case .noTarget:
            EmptyView()
        case .reading:
            ProgressView()
                .controlSize(.mini)
                .accessibilityLabel(String(localized: "Reading the columns…"))
        case .noTable:
            NoticeLabel(String(localized: "No such table"), severity: .error)
                .font(.caption)
        case .noColumns:
            NoticeLabel(String(localized: "No columns match"), severity: .error)
                .font(.caption)
            columnsButton(for: table)
        case .mapped(let count, let skipped):
            Text(skipped == 0
                ? String(format: String(localized: "%lld mapped"), Int64(count))
                : String(format: String(localized: "%1$lld mapped, %2$lld skipped"), Int64(count), Int64(skipped)))
                .font(.caption)
                .foregroundStyle(.secondary)
            columnsButton(for: table)
        }
    }

    private func columnsButton(for table: String) -> some View {
        Button(String(localized: "Columns…")) { transfer.inspectedTable = CatalogName(table) }
            .controlSize(.small)
            .help(String(localized: "Choose which source column writes each destination column"))
            .popover(isPresented: Binding(
                get: { transfer.inspectedTable == CatalogName(table) },
                set: { if !$0, transfer.inspectedTable == CatalogName(table) { transfer.inspectedTable = nil } }
            ), arrowEdge: .trailing) {
                if let target = transfer.target {
                    ColumnMappingPopover(
                        title: String(format: String(localized: "Columns for %@"), table),
                        tableName: table,
                        sourceTitle: table,
                        fields: transfer.sourceColumns[catalogName: table] ?? [],
                        columns: transfer.targetColumns[catalogName: table] ?? [],
                        current: transfer.mapping(for: table),
                        scope: TableScope(table: table, in: target.scope),
                        onApply: { transfer.setMapping($0, for: table) },
                        onCancel: { transfer.inspectedTable = nil }
                    )
                }
            }
    }
}
