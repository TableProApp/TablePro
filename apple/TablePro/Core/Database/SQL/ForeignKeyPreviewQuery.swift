//
//  ForeignKeyPreviewQuery.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// The single-row lookup behind Preview Referenced Row, out of the popover so its clause can be tested.
enum ForeignKeyPreviewQuery {
    struct KeyColumn {
        let quotedName: String
        let escapedValue: String
        var typedLiteral: String?
    }

    // The connected driver's window first: it knows the server's release (Oracle before 12c has no OFFSET ... FETCH).
    static func singleRow(
        quotedTable: String,
        key: [KeyColumn],
        stringLiteralPrefix: String,
        dialect: SQLDialectDescriptor?,
        driver: (any PluginDatabaseDriver)? = nil,
        columns: String = "*"
    ) -> String {
        let condition = key.map { column in
            let literal = column.typedLiteral ?? "\(stringLiteralPrefix)'\(column.escapedValue)'"
            return "\(column.quotedName) = \(literal)"
        }.joined(separator: " AND ")
        let statement = "SELECT \(columns) FROM \(quotedTable) WHERE \(condition)"
        if let windowed = driver?.windowedStatement(statement, columns: [], limit: 1, offset: 0) {
            return windowed
        }
        return "\(statement) \(limitClause(dialect: dialect))"
    }

    // T-SQL parses OFFSET ... FETCH as part of ORDER BY, so the dialect's filler travels with it; an empty one needs none.
    static func limitClause(dialect: SQLDialectDescriptor?) -> String {
        switch dialect?.paginationStyle ?? .limit {
        case .offsetFetch:
            let orderBy = dialect?.offsetFetchOrderBy ?? ""
            let orderByPrefix = orderBy.isEmpty ? "" : "\(orderBy) "
            return "\(orderByPrefix)OFFSET 0 ROWS FETCH NEXT 1 ROWS ONLY"
        case .limit:
            return "LIMIT 1"
        }
    }
}
