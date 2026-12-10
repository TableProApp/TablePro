//
//  TableListingPresentation.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Show All Tables in people's words: the columns every driver's listing shares, titled and in one order, sizes as
// the Finder writes them, and the kind as a word. A column only one driver reports keeps its place after them.
internal enum TableListingPresentation {
    internal enum Format: Equatable {
        case text
        case count
        case bytes
        case kind
    }

    internal struct Column: Equatable {
        let title: String
        let source: Int
        let format: Format
    }

    internal struct Result {
        let rows: TableRows
        // A size or count sorts by its number, not by "8 KB" against "16 KB".
        let sortKeys: [RowID: [Double?]]
    }

    private struct Known {
        let names: Set<String>
        let title: String
        let format: Format
    }

    private static var known: [Known] {
        [
            Known(names: ["name", "table_name"], title: String(localized: "Name"), format: .text),
            Known(names: ["kind", "type", "table_type"], title: String(localized: "Kind"), format: .kind),
            Known(names: ["estimated_rows", "rows", "row_count", "num_rows"], title: String(localized: "Rows"), format: .count),
            Known(names: ["total_size", "size"], title: String(localized: "Size"), format: .bytes),
            Known(names: ["index_size"], title: String(localized: "Indexes"), format: .bytes),
            Known(names: ["comment"], title: String(localized: "Comment"), format: .text)
        ]
    }

    // The tab already names its schema, so a schema column only repeats it.
    private static let dropped: Set<String> = ["schema", "schema_name"]

    private static var otherTitles: [String: (String, Format)] {
        [
            "data_size": (String(localized: "Data"), .bytes),
            "schema": (String(localized: "Schema"), .text),
            "schema_name": (String(localized: "Schema"), .text),
            "charset": (String(localized: "Character Set"), .text),
            "collation": (String(localized: "Collation"), .text)
        ]
    }

    internal static func columns(for raw: [String], keepsSchema: Bool = false) -> [Column] {
        let lowered = raw.map { $0.lowercased() }
        var used = Set<Int>()
        var result: [Column] = []
        for entry in known {
            guard let index = lowered.indices.first(where: { !used.contains($0) && entry.names.contains(lowered[$0]) }) else {
                continue
            }
            used.insert(index)
            result.append(Column(title: entry.title, source: index, format: entry.format))
        }
        for index in raw.indices where !used.contains(index) && (keepsSchema || !dropped.contains(lowered[index])) {
            let other = otherTitles[lowered[index]]
            result.append(Column(title: other?.0 ?? raw[index], source: index, format: other?.1 ?? .text))
        }
        return result
    }

    // A driver that lists every schema at once (SQL Server) keeps the column, or two orders tables read the same.
    internal static func present(_ raw: TableRows) -> Result {
        let schemaIndex = raw.columns.firstIndex { dropped.contains($0.lowercased()) }
        // Read through the rows' own reader: a fetched result keeps its values in the columnar store.
        let schemas = Set(raw.rows.indices.compactMap { index in schemaIndex.map { raw.value(at: index, column: $0).asText ?? "" } })
        let columns = columns(for: raw.columns, keepsSchema: schemas.count > 1)
        var rows = ContiguousArray<Row>()
        rows.reserveCapacity(raw.rows.count)
        var keys: [RowID: [Double?]] = [:]
        for (index, row) in raw.rows.enumerated() {
            let values = columns.map { raw.value(at: index, column: $0.source) }
            rows.append(Row(id: row.id, values: ContiguousArray(zip(values, columns).map { format($0, as: $1.format) })))
            keys[row.id] = zip(values, columns).map { value, column in
                column.format == .count || column.format == .bytes ? number(value) : nil
            }
        }
        let titles = columns.map(\.title)
        return Result(
            rows: TableRows(
                rows: rows,
                columns: titles,
                columnTypes: Array(repeating: .text(rawType: nil), count: titles.count),
                columnNullable: Dictionary(titles.map { ($0, true) }, uniquingKeysWith: { first, _ in first })
            ),
            sortKeys: keys
        )
    }

    // "0 KB" for an empty table, never the formatter's "Zero KB".
    internal static func byteText(_ bytes: Int64) -> String {
        let formatter = ByteCountFormatter()
        formatter.countStyle = .file
        formatter.allowsNonnumericFormatting = false
        return formatter.string(fromByteCount: bytes)
    }

    internal static func format(_ value: PluginCellValue, as format: Format) -> PluginCellValue {
        switch format {
        case .text:
            return value
        case .count:
            guard let count = number(value), count >= 0 else { return value }
            return .text(Int64(count).formatted(.number))
        case .bytes:
            guard let bytes = number(value), bytes >= 0 else { return value }
            return .text(byteText(Int64(bytes)))
        case .kind:
            guard let text = value.asText, !text.isEmpty else { return value }
            return .text(kindTitle(text))
        }
    }

    // "BASE TABLE" and "TABLE" are both a table; anything else reads as its words, "MATERIALIZED VIEW" as Materialized View.
    internal static func kindTitle(_ raw: String) -> String {
        let upper = raw.uppercased()
        switch upper {
        case "TABLE", "BASE TABLE": return String(localized: "Table")
        case "VIEW": return String(localized: "View")
        case "MATERIALIZED VIEW": return String(localized: "Materialized View")
        case "PARTITIONED TABLE": return String(localized: "Partitioned Table")
        case "FOREIGN TABLE": return String(localized: "Foreign Table")
        case "SYSTEM VIEW": return String(localized: "System View")
        default: return raw.lowercased().capitalized
        }
    }

    private static func number(_ value: PluginCellValue) -> Double? {
        guard let text = value.asText?.trimmingCharacters(in: .whitespaces), !text.isEmpty else { return nil }
        return Double(text)
    }

    internal static func sorted(_ result: Result, by state: SortState) -> TableRows {
        let ordering = state.columns.filter { result.rows.columns.indices.contains($0.columnIndex) }
        guard !ordering.isEmpty else { return result.rows }
        var rows = result.rows
        let ordered = rows.rows.enumerated().sorted { lhs, rhs in
            for column in ordering {
                let index = column.columnIndex
                let comparison: ComparisonResult
                if let left = result.sortKeys[lhs.element.id]?[index], let right = result.sortKeys[rhs.element.id]?[index] {
                    comparison = left == right ? .orderedSame : (left < right ? .orderedAscending : .orderedDescending)
                } else {
                    comparison = (lhs.element[index].asText ?? "").localizedStandardCompare(rhs.element[index].asText ?? "")
                }
                guard comparison != .orderedSame else { continue }
                return column.direction == .ascending ? comparison == .orderedAscending : comparison == .orderedDescending
            }
            return lhs.offset < rhs.offset
        }
        rows.reorderRows(ContiguousArray(ordered.map(\.element)))
        return rows
    }
}
