//
//  ForeignKeyLookupQuery.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLQuoting

// Decides which columns may carry a predicate: PostgreSQL refuses a LIKE on a date or a word against an integer,
// and either one turns the whole picker into an error banner.
enum ForeignKeyLookupQuery {
    static let rowLimit = 50

    enum Match {
        // The term in a label or in the key.
        case term
        // The key is the whole term. A search ordered by key can fill its page before it reaches that row.
        case exactKey
    }

    // Nil when the term names nothing this table can be searched on, which the caller reports apart from no match, or
    // when the key cannot be compared with it.
    // The connected driver's window goes first: it knows the server's release, and the dialect does not.
    static func rows(
        quotedTable: String,
        key: ForeignKeyLookupColumn,
        labels: [ForeignKeyLookupColumn],
        searchTerm: String,
        matching match: Match = .term,
        dialect: SQLDialectDescriptor,
        stringLiteralPrefix: String,
        databaseType: DatabaseType? = nil,
        stringEscapes: SQLStringEscapes? = nil,
        driver: (any PluginDatabaseDriver)? = nil,
        quoteIdentifier: @escaping (String) -> String
    ) -> String? {
        let selected = selectedColumns(key: key, labels: labels)
        let selectList = selected.map { quoteIdentifier($0.name) }.joined(separator: ", ")
        let generator = FilterSQLGenerator(
            dialect: dialect,
            columns: selected.map(\.name),
            columnTypes: selected.map(\.type),
            quoteIdentifier: quoteIdentifier,
            stringLiteralPrefix: stringLiteralPrefix,
            databaseType: databaseType,
            stringEscapes: stringEscapes,
            server: driver?.serverIdentity
        )

        let term = searchTerm.trimmingCharacters(in: .whitespacesAndNewlines)
        var conditions: [String]
        switch match {
        case .term:
            // A nullable UNIQUE key sorts its NULLs first, and a page of them reads as an empty list.
            conditions = [generator.generateConditions(
                from: [TableFilter(columnName: key.name, filterOperator: .isNotNull)]
            )].filter { !$0.isEmpty }
            if !term.isEmpty {
                let filters = searchFilters(key: key, labels: labels, term: term)
                guard !filters.isEmpty else { return nil }
                let search = generator.generateConditions(from: filters, logicMode: .or)
                guard !search.isEmpty else { return nil }
                conditions.append(filters.count > 1 ? "(\(search))" : search)
            }
        case .exactKey:
            guard let filter = exactKeyFilter(key: key, term: term),
                  let condition = generator.generateCondition(from: filter) else { return nil }
            conditions = [condition]
        }

        var sql = "SELECT \(selectList) FROM \(quotedTable)"
        if !conditions.isEmpty {
            sql += " WHERE \(conditions.joined(separator: " AND "))"
        }
        let quotedKey = quoteIdentifier(key.name)
        if let windowed = driver?.windowedStatement(
            "\(sql) ORDER BY \(quotedKey)", columns: selected.map(\.name), limit: rowLimit, offset: 0
        ) {
            return windowed
        }
        return sql + " " + orderAndLimitClause(quotedKey: quotedKey, dialect: dialect)
    }

    // Each name once: a repeat reads as a duplicate column, and a window that wraps the statement refuses it.
    static func selectedColumns(
        key: ForeignKeyLookupColumn,
        labels: [ForeignKeyLookupColumn]
    ) -> [ForeignKeyLookupColumn] {
        var seen: Set<String> = [key.name]
        return [key] + labels.filter { seen.insert($0.name).inserted }
    }

    // The key carries the order, so the dialect's filler ORDER BY is never needed here.
    static func orderAndLimitClause(quotedKey: String, dialect: SQLDialectDescriptor) -> String {
        switch dialect.paginationStyle {
        case .offsetFetch:
            return "ORDER BY \(quotedKey) OFFSET 0 ROWS FETCH NEXT \(rowLimit) ROWS ONLY"
        case .limit:
            return "ORDER BY \(quotedKey) LIMIT \(rowLimit)"
        }
    }

    // A label that takes no LIKE is shown but not searched, so it costs one column a search, not the query an error.
    private static func searchFilters(
        key: ForeignKeyLookupColumn,
        labels: [ForeignKeyLookupColumn],
        term: String
    ) -> [TableFilter] {
        var filters = selectedColumns(key: key, labels: labels)
            .dropFirst()
            .filter(\.supportsPatternMatch)
            .map { TableFilter(columnName: $0.name, filterOperator: .contains, value: term) }
        if let keyFilter = keyFilter(key: key, term: term) {
            filters.append(keyFilter)
        }
        return filters
    }

    // A float prints another number than the one it holds on some servers, so no row there does not mean no such key.
    private static func exactKeyFilter(key: ForeignKeyLookupColumn, term: String) -> TableFilter? {
        guard !term.isEmpty, !key.isApproximateNumber, keyFilter(key: key, term: term) != nil else { return nil }
        return TableFilter(columnName: key.name, filterOperator: .equal, value: term, isCaseSensitive: true)
    }

    // Equality only for a term the engine reads as the key's type: `id = 'abc'` on an integer is an error, not no rows.
    private static func keyFilter(key: ForeignKeyLookupColumn, term: String) -> TableFilter? {
        if key.supportsPatternMatch {
            return TableFilter(columnName: key.name, filterOperator: .contains, value: term)
        }
        if ColumnTypeSQLQuoting.isNumericLiteral(term, for: key.type) {
            return TableFilter(columnName: key.name, filterOperator: .equal, value: term)
        }
        guard key.isUuid, UUID(uuidString: term) != nil else { return nil }
        return TableFilter(columnName: key.name, filterOperator: .equal, value: term)
    }
}
