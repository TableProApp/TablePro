//
//  ResultRerun.swift
//  TablePro
//

import Foundation

/// A statement as the editor holds it, `:name` placeholders and all, with the values its run bound to them.
///
/// A parameterized result is run again from this form, not from the driver's `?` or `$1` text and its list of values.
/// An edit such as replacing the statement's own ORDER BY can remove a placeholder from that text while its value
/// stays in the list, and every later value then lands one place early. Converting this form after the edit reads
/// the placeholders and their values from the same text, so the two cannot disagree.
struct NamedParameterStatement: Equatable, Sendable {
    let sql: String
    let parameters: [QueryParameter]
}

/// What running a query result again sends.
enum ResultRerun: Equatable {
    case statement(String)
    /// Bound to the values the result ran with, not to whatever the parameter panel holds now.
    case parameterized(NamedParameterStatement)

    var sql: String {
        switch self {
        case .statement(let sql):
            sql
        case .parameterized(let statement):
            statement.sql
        }
    }

    var boundParameters: [QueryParameter]? {
        guard case .parameterized(let statement) = self else { return nil }
        return statement.parameters
    }

    func transformingSQL(_ transform: (String) -> String) -> ResultRerun {
        switch self {
        case .statement(let sql):
            .statement(transform(sql))
        case .parameterized(let statement):
            .parameterized(NamedParameterStatement(sql: transform(statement.sql), parameters: statement.parameters))
        }
    }
}

extension ResultSet {
    // Nil for rows with no statement of their own, such as one a SQL Server batch returned, or positional values with
    // no named statement beside them.
    var rerun: ResultRerun? {
        if let namedParameterStatement { return .parameterized(namedParameterStatement) }
        guard let baseQuery, baseQueryParameterValues?.isEmpty ?? true else { return nil }
        return .statement(baseQuery)
    }
}

extension QueryTab {
    // The result's own statement, never the editor text, which can hold other statements, writes included. Fetch All
    // clears the pagination copy once it has every row, so it is read from the result.
    @MainActor
    var resultRerun: ResultRerun? {
        guard let result = display.activeResultSet else {
            return .statement(pagination.baseQueryForMore ?? content.query)
        }
        return result.rerun
    }

    // A header sort replaces the statement's ORDER BY, so clearing it runs the statement as written, whose own sort a
    // tie-based or T-SQL OFFSET limit needs.
    @MainActor
    var sortRerun: ResultRerun? {
        display.activeResultSet?.writtenRerun ?? resultRerun
    }
}
