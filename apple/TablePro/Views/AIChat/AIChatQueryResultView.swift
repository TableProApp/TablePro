//
//  AIChatQueryResultView.swift
//  TablePro
//

import SwiftUI
import TableProTheme

// A run_query reply in the conversation: the first rows, and the statement one click from a query tab.
struct AIChatQueryResultView: View {
    @Environment(\.commandActions) private var actions

    let result: ChatQueryResult
    let statement: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(result.summary)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer(minLength: 0)
                if let statement {
                    Button(String(localized: "Open in Query Tab")) {
                        actions?.newTab(initialQuery: statement)
                    }
                    .buttonStyle(.borderless)
                    .controlSize(.small)
                    .disabled(actions == nil)
                    .help(String(localized: "Opens the statement in a new query tab without running it"))
                }
            }
            if case .rows(let columns, let rows, _, _) = result {
                preview(columns: columns, rows: rows)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(String(localized: "Query result"))
    }

    // Rows wider than the pane scroll sideways with the indicator showing; a hidden one cut columns with no sign.
    private func preview(columns: [String], rows: [[String]]) -> some View {
        ScrollView(.horizontal) {
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 3) {
                GridRow {
                    ForEach(Array(columns.enumerated()), id: \.offset) { _, column in
                        Text(column)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                    }
                }
                Divider()
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                    GridRow {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                            Cell(value: cell)
                        }
                    }
                }
            }
            .textSelection(.enabled)
            .padding(.vertical, 4)
        }
        .scrollIndicators(.visible, axes: .horizontal)
    }

    // Rows are records, so a cell takes the grid's font and text slot, not the editor's.
    struct Cell: View {
        @ObservedObject private var themeEngine = ThemeEngine.shared

        let value: String

        var body: some View {
            Text(value)
                .font(themeEngine.valueFontSwiftUI)
                .themeForeground(.gridText, native: .primary)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: 220, alignment: .leading)
        }
    }
}
