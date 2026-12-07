//
//  JSONRowInspectorView.swift
//  TablePro
//
//  The JSON tab of the right panel: the selected row as a filterable JSON tree
//  whose foreign keys expand into the rows they reference.
//

import SwiftUI
import TableProTheme

struct JSONRowInspectorView: View {
    @ObservedObject var viewModel: JSONRowInspectorViewModel

    let snapshot: JSONRowSnapshot?
    let onOpenReferencedTable: (JSONForeignKeyRef, String) -> Void

    var body: some View {
        VStack(spacing: 0) {
            if snapshot != nil {
                toolbar
                Divider()
                tree
                    .themeBackground(.editorBackground, native: Color.clear, ignoresSafeAreaEdges: [])
            } else {
                emptyState
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    // MARK: - Empty State

    private var emptyState: some View {
        UnavailableStateView(
            String(localized: "No Row Selected"),
            systemImage: "curlybraces",
            description: Text(String(localized: "Select a row to view it as JSON"))
        )
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // MARK: - Toolbar

    // The filter alone: Copy Visible, the expansion commands and Always Expand Foreign Keys are in the header's menu.
    private var toolbar: some View {
        VStack(alignment: .leading, spacing: 4) {
            filterField
            if viewModel.isFilterInvalid {
                Label(String(localized: "Not a valid regular expression"), systemImage: "exclamationmark.triangle")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .accessibilityIdentifier("json-row-filter-issue")
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
    }

    private var filterField: some View {
        NativeSearchField(
            text: $viewModel.filterText,
            placeholder: String(localized: "Filter by text or /regex/"),
            controlSize: .small,
            accessibilityIdentifier: "json-row-filter"
        )
        .help(String(localized: "Filter keys and values. Wrap in slashes for a regular expression."))
    }

    // MARK: - Tree

    @ViewBuilder
    private var tree: some View {
        let rows = viewModel.displayRows
        if rows.isEmpty {
            // Only a filter can empty a row that has columns, so anything else is the absence of a row.
            if viewModel.isFiltering { noMatches } else { emptyState }
        } else {
            ScrollView(.vertical) {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(rows) { row in
                        JSONNodeRowView(
                            row: row,
                            onToggle: { viewModel.toggle(row: row) },
                            onOpenReferencedTable: onOpenReferencedTable
                        )
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .topLeading)
            }
            .accessibilityLabel(String(localized: "Row as JSON"))
        }
    }

    private var noMatches: some View {
        UnavailableStateView(
            String(localized: "No Matches"),
            systemImage: "magnifyingglass",
            description: Text(String(localized: "No key or value matches this filter"))
        )
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
