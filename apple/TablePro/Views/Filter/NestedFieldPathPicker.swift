//
//  NestedFieldPathPicker.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// Every nested path the driver sampled, grouped by top-level field. The column menu carries only the shallow
// paths, so this is the route to a deeper one, and the search field doubles as entry for a path the sample missed.
struct NestedFieldPathPicker: View {
    let fieldPaths: [PluginFieldPath]
    let order: FilterColumnOrder
    let currentValue: String
    let onCommit: (String) -> Void
    let onDismiss: () -> Void

    @State private var searchText = ""

    private var visibleGroups: [FilterColumnMenu.Group] {
        FilterColumnMenu.grouped(fieldPaths.filter { $0.depth > 1 && matches($0.path) }, order: order)
    }

    private func matches(_ path: String) -> Bool {
        guard !searchText.isEmpty else { return true }
        return path.localizedCaseInsensitiveContains(searchText)
    }

    private var totalFilteredCount: Int {
        visibleGroups.reduce(0) { $0 + $1.paths.count }
    }

    private var listHeight: CGFloat {
        ChooserMetrics.height(rows: totalFilteredCount, headers: visibleGroups.count, visibleRows: 12)
    }

    var body: some View {
        VStack(spacing: 8) {
            NativeSearchField(
                text: $searchText,
                placeholder: String(localized: "Search or type a field path…"),
                onSubmit: { commitFreeform() },
                focusOnAppear: true,
                accessibilityIdentifier: "nested-field-path-search"
            )
            .padding([.horizontal, .top])

            if totalFilteredCount == 0 {
                emptyState
                    .frame(height: 200)
            } else {
                pathList
            }
        }
        .frame(width: 320)
        .accessibilityLabel(String(localized: "Nested field path"))
    }

    private var pathList: some View {
        List {
            ForEach(visibleGroups, id: \.parent) { group in
                Section(group.parent) {
                    ForEach(group.paths, id: \.path) { path in
                        Button { onCommit(path.path); onDismiss() } label: {
                            pathRow(path)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
        .listStyle(.inset)
        .accessibilityLabel(String(localized: "Nested field path"))
        .frame(height: listHeight)
    }

    private var emptyState: some View {
        let trimmed = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        return StatePane(.empty(PaneState.Empty(
            title: String(localized: "No Matching Field Path"),
            message: trimmed.isEmpty
                ? String(localized: "The sampled documents hold no nested fields.")
                : String(localized: "Use the path as typed to filter a field the sample did not see."),
            systemImage: "magnifyingglass",
            primary: trimmed.isEmpty ? nil : PaneAction(
                String(format: String(localized: "Use “%@”"), trimmed),
                identifier: "nested-field-path-use-typed",
                perform: commitFreeform
            )
        )))
    }

    @ViewBuilder
    private func pathRow(_ path: PluginFieldPath) -> some View {
        HStack(spacing: 6) {
            Text(path.path)
            if path.path == currentValue {
                Image(systemName: "checkmark")
                    .foregroundStyle(.secondary)
                    .accessibilityLabel(String(localized: "Current"))
            }
            Spacer(minLength: 8)
            if !path.arrayPrefixes.isEmpty {
                Image(systemName: "list.bullet.indent")
                    .imageScale(.small)
                    .foregroundStyle(.secondary)
                    .help(String(localized: "Inside an array"))
                    .accessibilityLabel(String(localized: "Inside an array"))
            }
            Text(path.typeName)
                .foregroundStyle(.secondary)
        }
    }

    private func commitFreeform() {
        let trimmed = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        onCommit(trimmed)
        onDismiss()
    }
}
