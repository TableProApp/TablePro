//
//  ChatQueryResult.swift
//  TablePro
//

import Foundation
import TableProMCP

// What a run_query reply shows inline in the conversation. The transcript holds the reply as the JSON the model
// read, so the preview is decoded from it and a restored conversation needs no replay.
internal enum ChatQueryResult: Equatable {
    case rows(columns: [String], rows: [[String]], total: Int, isTruncated: Bool)
    case noRows
    case completed(rowsAffected: Int?)
    case unreadable

    internal static let previewRowLimit = 5
    internal static let previewColumnLimit = 6

    // A write comes back with no columns, and a query that matched nothing still names its columns.
    internal static func decode(_ json: String) -> ChatQueryResult {
        guard let data = json.data(using: .utf8),
              let decoded = try? JSONDecoder().decode(JsonValue.self, from: data),
              case .object(let payload) = decoded,
              case .array(let columnValues)? = payload["columns"],
              case .array(let rowValues)? = payload["rows"] else { return .unreadable }

        guard !columnValues.isEmpty else {
            guard rowValues.isEmpty else { return .unreadable }
            return .completed(rowsAffected: payload["rows_affected"]?.intValue)
        }
        guard !rowValues.isEmpty else { return .noRows }

        let columns = columnValues.prefix(previewColumnLimit).map { value -> String in
            guard case .string(let name) = value else { return "" }
            return name
        }
        var rows: [[String]] = []
        for rowValue in rowValues.prefix(previewRowLimit) {
            guard case .array(let cells) = rowValue else { return .unreadable }
            rows.append(cells.prefix(previewColumnLimit).map(cellText))
        }
        let total = payload["row_count"]?.intValue ?? rowValues.count
        let isTruncated: Bool
        if case .bool(let flag)? = payload["is_truncated"] {
            isTruncated = flag
        } else {
            isTruncated = false
        }
        return .rows(columns: columns, rows: rows, total: total, isTruncated: isTruncated)
    }

    internal var summary: String {
        switch self {
        case .rows(_, _, let total, let isTruncated):
            let count = total.formatted(.number.grouping(.automatic))
            if isTruncated {
                return String(format: String(localized: "First %@ rows"), count)
            }
            return total == 1
                ? String(localized: "1 row")
                : String(format: String(localized: "%@ rows"), count)
        case .noRows:
            return String(localized: "No rows")
        case .completed(let rowsAffected):
            guard let rowsAffected else { return String(localized: "Statement completed") }
            guard rowsAffected > 0 else { return String(localized: "No rows changed") }
            let count = rowsAffected.formatted(.number.grouping(.automatic))
            return rowsAffected == 1
                ? String(localized: "1 row changed")
                : String(format: String(localized: "%@ rows changed"), count)
        case .unreadable:
            return String(localized: "Result")
        }
    }

    private static func cellText(_ value: JsonValue) -> String {
        switch value {
        case .null: "NULL"
        case .string(let text): text
        case .int(let number): String(number)
        case .double(let number): String(number)
        case .bool(let flag): flag ? "true" : "false"
        case .array, .object: value.jsonString(prettyPrinted: false)
        }
    }
}
