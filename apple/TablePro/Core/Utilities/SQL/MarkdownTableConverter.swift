//
//  MarkdownTableConverter.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal struct MarkdownTableConverter {
    internal let columns: [String]
    internal let columnTypes: [ColumnType]

    func generateMarkdown(rows: some Sequence<[PluginCellValue]>) -> String {
        let columnCount = columns.count
        guard columnCount > 0 else { return "" }

        var result = String()
        result.reserveCapacity(rows.underestimatedCount * columnCount * 16)

        result.append("| ")
        result.append(columns.map(Self.encode).joined(separator: " | "))
        result.append(" |\n")

        result.append("|")
        for _ in 0..<columnCount {
            result.append(" --- |")
        }
        result.append("\n")

        for row in rows {
            result.append("| ")
            for idx in 0..<columnCount {
                if idx > 0 { result.append(" | ") }

                guard row.indices.contains(idx) else {
                    result.append("NULL")
                    continue
                }

                let columnType = columnTypes.indices.contains(idx) ? columnTypes[idx] : nil
                let text = RowValueCopyFormatter.copyText(cell: row[idx], columnType: columnType) ?? "NULL"
                result.append(Self.encode(text))
            }
            result.append(" |\n")
        }

        return result
    }

    static func encode(_ value: String) -> String {
        var result = String()
        result.reserveCapacity((value as NSString).length)

        for scalar in value.unicodeScalars {
            switch scalar {
            case "|":
                result.append("\\|")
            case "\n", "\r":
                result.append("<br>")
            default:
                result.append(Character(scalar))
            }
        }

        return result
    }
}
