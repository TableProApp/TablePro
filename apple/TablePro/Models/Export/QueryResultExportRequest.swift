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
    case rows(tableRows: TableRows, selectedRowIDs: Set<RowID>?, fillUnloaded: UnloadedValueFill?)
    case streamingQuery(query: String, sourceTableName: String? = nil, generatedColumns: Set<String> = [])
    case resultSets([QueryResultExportNamedSet])

    internal var isStreaming: Bool {
        if case .streamingQuery = self { return true }
        return false
    }

    internal var supportsCustomSQLTableName: Bool {
        switch self {
        case .rows, .streamingQuery: return true
        case .resultSets: return false
        }
    }
}

internal struct QueryResultExportScope: Identifiable {
    internal let id: String
    internal let title: String
    internal let rowCount: Int?
    internal let isApproximateRowCount: Bool
    internal let notice: String?
    internal let noticeSeverity: NoticeSeverity
    internal let source: QueryResultExportSource

    internal init(
        id: String,
        title: String,
        rowCount: Int?,
        isApproximateRowCount: Bool = false,
        notice: String? = nil,
        noticeSeverity: NoticeSeverity = .warning,
        source: QueryResultExportSource
    ) {
        self.id = id
        self.title = title
        self.rowCount = rowCount
        self.isApproximateRowCount = isApproximateRowCount
        self.notice = notice
        self.noticeSeverity = noticeSeverity
        self.source = source
    }
}

internal struct QueryResultExportRequest {
    internal let connection: DatabaseConnection
    internal let executionScope: DatabaseScope?
    internal let title: String
    internal let suggestedFileName: String
    internal let defaultSQLTableName: String
    internal let scopes: [QueryResultExportScope]
    internal let initialScopeId: String?

    internal init(
        connection: DatabaseConnection,
        executionScope: DatabaseScope? = nil,
        title: String,
        suggestedFileName: String,
        defaultSQLTableName: String? = nil,
        scopes: [QueryResultExportScope],
        initialScopeId: String? = nil
    ) {
        self.connection = connection
        self.executionScope = executionScope
        self.title = title
        self.suggestedFileName = suggestedFileName
        self.defaultSQLTableName = defaultSQLTableName ?? suggestedFileName
        self.scopes = scopes
        self.initialScopeId = initialScopeId
    }

    internal static func uniqueSetNames(
        for origins: [String?],
        comparing key: (String) -> String = { $0 }
    ) -> [String] {
        // Even quoted identifiers can be case-insensitive. Reserve real INSERT targets before naming results.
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

    internal var initialScope: QueryResultExportScope? {
        scope(withId: initialScopeId) ?? scopes.first
    }

    internal func scope(withId id: String?) -> QueryResultExportScope? {
        guard let id else { return nil }
        return scopes.first { $0.id == id }
    }
}
