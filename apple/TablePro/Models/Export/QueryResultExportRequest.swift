//
//  QueryResultExportRequest.swift
//  TablePro
//

import Foundation

internal enum QueryResultExportScopeID {
    internal static let selected = "selected"
    internal static let loaded = "loaded"
    internal static let all = "all"
    internal static let allResultSets = "allResultSets"
}

internal struct QueryResultExportNamedSet {
    internal let name: String
    internal let tableRows: TableRows
}

internal enum QueryResultExportSource {
    case rows(TableRows, selected: Set<RowID>? = nil, fillUnloaded: UnloadedValueFill? = nil)
    // `maskedAs` holds the tables the masking rules are matched with; see `MaskingExportDataSource.Source`.
    case streamingQuery(String, maskedAs: [String?], generatedColumns: Set<String>)
    case resultSets([QueryResultExportNamedSet])

    internal var isStreaming: Bool {
        if case .streamingQuery = self { return true }
        return false
    }

    // Rows loaded before a masking rule was saved take the rule now, matched as the grid matches it on a save.
    internal func masked(by policy: MaskingPolicy, table: String?) -> QueryResultExportSource {
        func masked(_ rows: TableRows) -> TableRows {
            guard !policy.isEmpty, rows.rowShape.exportPolicy != policy else { return rows }
            var rows = rows
            let masks = policy.columnMasks(table: table, columns: rows.columns, columnTypes: rows.columnTypes)
            rows.addMasks(masks, policy: policy, table: table)
            return rows
        }
        switch self {
        case .rows(let rows, let selected, let fillUnloaded):
            return .rows(masked(rows), selected: selected, fillUnloaded: fillUnloaded)
        case .resultSets(let sets):
            return .resultSets(sets.map { QueryResultExportNamedSet(name: $0.name, tableRows: masked($0.tableRows)) })
        case .streamingQuery:
            return self
        }
    }
}

internal struct QueryResultExportScope {
    internal let choice: ExportRowChoice
    internal let source: QueryResultExportSource
}

internal struct QueryResultExportRequest {
    internal let connection: DatabaseConnection
    internal let executionScope: DatabaseScope?
    internal let title: String
    internal let suggestedFileName: String
    internal let scopes: [QueryResultExportScope]
    internal let initialScopeId: String
    // The one table a table tab shows. Nil for a query, whose rules match by column name.
    internal var table: String?
    internal var revealsMaskedValues = false

    internal func scope(withId id: String?) -> QueryResultExportScope? {
        scopes.first { $0.choice.id == id }
    }

    // A set is named after the table it read. A label can quote the SQL, so a set with no table gets a number.
    internal static func uniqueSetNames(
        for origins: [String?],
        comparing key: (String) -> String = { $0 }
    ) -> [String] {
        // Even quoted identifiers can be case-insensitive, so no number may land on a real table's name.
        let reserved = Set(origins.compactMap { $0 }.map { key($0).lowercased() })
        var seen: Set<String> = []
        var nextOrdinal = 1
        return origins.enumerated().map { index, origin in
            if let origin, seen.insert(key(origin)).inserted { return origin }
            nextOrdinal = max(nextOrdinal, index + 1)
            while reserved.contains("result_\(nextOrdinal)") {
                nextOrdinal += 1
            }
            defer { nextOrdinal += 1 }
            return "result_\(nextOrdinal)"
        }
    }
}
