//
//  SQLRowLimitClause.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal enum SQLRowLimitClause {
    internal enum Style: Equatable {
        case limit
        case offsetFetch
        case top
    }

    internal static func style(for dialect: SQLDialectDescriptor?) -> Style {
        guard let dialect else { return .limit }
        if dialect.paginationStyle == .offsetFetch { return .offsetFetch }
        if dialect.autoLimitStyle == .top { return .top }
        return .limit
    }

    internal static func select(
        columns: String,
        from source: String,
        where condition: String? = nil,
        orderBy: String? = nil,
        limit: Int? = nil,
        dialect: SQLDialectDescriptor?
    ) -> String {
        guard let limit else {
            return base(columns: columns, from: source, where: condition, top: nil) + orderClause(orderBy)
        }
        switch style(for: dialect) {
        case .limit:
            return base(columns: columns, from: source, where: condition, top: nil)
                + orderClause(orderBy) + " LIMIT \(limit)"
        case .top:
            return base(columns: columns, from: source, where: condition, top: limit) + orderClause(orderBy)
        case .offsetFetch:
            let ordering = orderBy.map { " ORDER BY \($0)" } ?? fillerOrdering(dialect)
            return base(columns: columns, from: source, where: condition, top: nil)
                + ordering + " OFFSET 0 ROWS FETCH NEXT \(limit) ROWS ONLY"
        }
    }

    // The connected driver spells the window first: it knows the server's release, and the per-type dialect does not.
    internal static func select(
        columns: String,
        from source: String,
        where condition: String? = nil,
        orderBy: String? = nil,
        limit: Int? = nil,
        driver: (any PluginDatabaseDriver)?,
        dialect: SQLDialectDescriptor?
    ) -> String {
        if let limit, let windowed = driver?.windowedStatement(
            base(columns: columns, from: source, where: condition, top: nil) + orderClause(orderBy),
            columns: [], limit: limit, offset: 0
        ) {
            return windowed
        }
        return select(columns: columns, from: source, where: condition, orderBy: orderBy, limit: limit, dialect: dialect)
    }

    // `windowedColumns` stands in for `columns` only in the text the driver's window gets.
    internal static func select(
        columns: String,
        from source: String,
        where condition: String?,
        limit: Int?,
        driver: any PluginDatabaseDriver,
        databaseType: DatabaseType,
        windowedColumns: String? = nil
    ) -> String {
        let unlimited = base(columns: columns, from: source, where: condition, top: nil)
        guard let limit else { return unlimited }
        let routed = windowedColumns.map { base(columns: $0, from: source, where: condition, top: nil) } ?? unlimited
        if let windowed = driver.windowedStatement(routed, columns: [], limit: limit, offset: 0) {
            return windowed
        }
        if let injected = driver.injectRowLimit(unlimited, limit: limit) {
            return injected
        }
        return leadingRows(
            columns: columns,
            from: source,
            where: condition,
            limit: limit,
            dialect: PluginMetadataRegistry.shared.snapshot(for: databaseType)?.editor.sqlDialect
        )
    }

    private static func leadingRows(
        columns: String,
        from source: String,
        where condition: String?,
        limit: Int,
        dialect: SQLDialectDescriptor?
    ) -> String {
        switch dialect?.autoLimitStyle ?? .limit {
        case .top:
            return base(columns: columns, from: source, where: condition, top: limit)
        case .fetchFirst:
            return base(columns: columns, from: source, where: condition, top: nil)
                + " FETCH FIRST \(limit) ROWS ONLY"
        case .limit:
            return base(columns: columns, from: source, where: condition, top: nil) + " LIMIT \(limit)"
        default:
            return select(columns: columns, from: source, where: condition, limit: limit, dialect: dialect)
        }
    }

    // Nil when no name repeats. A window that wraps the statement in an inline view (ROWNUM before Oracle 12c) is
    // refused a repeated name with ORA-00918, so each repeat gets an alias of its own, short enough for the 30 bytes
    // Oracle 11g and 12.1 allow whatever the column's own length (ORA-00972).
    internal static func distinctlyNamedList(_ names: [String], quote: (String) -> String) -> String? {
        guard Set(names).count < names.count else { return nil }
        var taken = Set(names)
        var seen: Set<String> = []
        var next = 1
        return names.map { name in
            guard seen.insert(name).inserted else {
                while taken.contains("tablepro_\(next)") { next += 1 }
                let alias = "tablepro_\(next)"
                taken.insert(alias)
                return "\(quote(name)) AS \(quote(alias))"
            }
            return quote(name)
        }.joined(separator: ", ")
    }

    private static func base(columns: String, from source: String, where condition: String?, top: Int?) -> String {
        var sql = "SELECT "
        if let top {
            sql += "TOP \(top) "
        }
        sql += "\(columns) FROM \(source)"
        if let condition {
            sql += " WHERE \(closedCondition(condition))"
        }
        return sql
    }

    // A user's filter can end in a `--` or `#` comment, which would swallow the limit or the `)` that follows it.
    // A line break is blank wherever it falls, so one closes any filter that may hold a comment.
    internal static func closedCondition(_ condition: String) -> String {
        condition.contains("--") || condition.contains("#") ? condition + "\n" : condition
    }

    private static func orderClause(_ orderBy: String?) -> String {
        guard let orderBy else { return "" }
        return " ORDER BY \(orderBy)"
    }

    private static func fillerOrdering(_ dialect: SQLDialectDescriptor?) -> String {
        let filler = dialect?.offsetFetchOrderBy ?? ""
        return filler.isEmpty ? "" : " \(filler)"
    }
}
