import SwiftUI
import TableProModels

nonisolated enum RowKey {
    static func columnIndex(columns: [ColumnInfo], primaryKeys: Set<String>) -> Int? {
        columns.firstIndex { primaryKeys.contains($0.name) } ?? (columns.isEmpty ? nil : 0)
    }

    // By position and not by name: a result can hold two columns of one name, and both have to show.
    static func cardColumns(columnCount: Int, keyColumn: Int?, limit: Int) -> [Int] {
        Array(RowGridLayout.displayOrder(columnCount: columnCount, keyColumn: keyColumn).prefix(max(limit, 0)))
    }

    static func accessibilityLabel(column: String, value: String?, rowNumber: Int) -> String {
        String.localizedStringWithFormat(
            String(localized: "%1$@ %2$@, row %3$lld"),
            column, RowGridLayout.measuredText(value ?? "NULL"), rowNumber
        )
    }
}

struct RowCard: View {
    let columns: [ColumnInfo]
    // Empty for a query's result, which has no key: its first column names the card.
    let columnDetails: [ColumnInfo]
    let row: [String?]
    var previewFieldCount: Int = DuoLayoutResolver.compactPreviewFieldCount

    private var shownColumns: [Int] {
        let primaryKeys = Set(columnDetails.filter(\.isPrimaryKey).map(\.name))
        return RowKey.cardColumns(
            columnCount: columns.count,
            keyColumn: RowKey.columnIndex(columns: columns, primaryKeys: primaryKeys),
            limit: previewFieldCount
        )
    }

    var body: some View {
        let shown = shownColumns
        VStack(alignment: .leading, spacing: 4) {
            ForEach(shown, id: \.self) { column in
                field(column, isTitle: column == shown.first)
            }

            if columns.count > shown.count {
                Text(verbatim: Self.moreColumns(columns.count - shown.count))
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }

    static func moreColumns(_ count: Int) -> String {
        count == 1
            ? String(localized: "+1 more column")
            : CountText.plural(String(localized: "+%lld more columns"), count)
    }

    private func field(_ column: Int, isTitle: Bool) -> some View {
        let value = row.indices.contains(column) ? row[column] : nil
        return HStack(spacing: 6) {
            Text(verbatim: columns[column].name)
                .font(isTitle ? .caption2 : .caption)
                .foregroundStyle(.secondary)
            Text(verbatim: value ?? "NULL")
                .font(isTitle ? .subheadline : .caption)
                .fontWeight(isTitle ? .medium : .regular)
                // Names are gray, so a value is not, unless it is missing.
                .foregroundStyle(value == nil ? .secondary : .primary)
                .lineLimit(1)
        }
    }
}
