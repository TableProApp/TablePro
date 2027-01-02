import Foundation
import TableProDatabase
import TableProModels
import TableProMSSQLCore
import TableProQuery

// A SQLite column with no type can hold the number 5 and the text '5' as two keys that both read as 5.
nonisolated enum SharedRowKey {
    // Invalid bytes in a SQL Server *_UTF8 column read as U+FFFD, the text a real U+FFFD reads as, so the key can
    // match a second row.
    static func unreadableKeyError(
        key: [(column: String, value: String)],
        columns: [ColumnInfo],
        type: DatabaseType
    ) -> AppError? {
        if type == .cloudflareD1, let pair = key.first(where: { pair in
            RoundedNumberText.isRounded(
                pair.value, columnType: FilterColumnKind.column(named: pair.column, in: columns)?.typeName
            )
        }) {
            return AppError(
                category: .query,
                title: String(localized: "Unreadable Key"),
                message: RoundedNumberText.refusal(column: pair.column),
                recovery: nil,
                underlying: nil
            )
        }
        guard type == .mssql, let pair = key.first(where: { !MSSQLRowMatch.identifiesRow($0.value) }) else { return nil }
        return AppError(
            category: .query,
            title: String(localized: "Unreadable Key"),
            message: String(
                format: String(localized: "%@ holds text the server sent in a form that could not be read, so the row cannot be found."),
                pair.column
            ),
            recovery: nil,
            underlying: nil
        )
    }

    static func error(for refusal: RowChangeRefusal) -> AppError {
        switch refusal {
        case .rowNotFound, .notApplied:
            AppError(
                category: .query,
                title: String(localized: "Row Not Found"),
                message: CellLookupError.rowNotFound.localizedDescription,
                recovery: String(localized: "Reload the table to see the row as it is now."),
                underlying: CellLookupError.rowNotFound
            )
        case .identicalRows:
            AppError(
                category: .query,
                title: String(localized: "Identical Rows"),
                message: String(localized: "Another row holds the same value in every column, so this row cannot be changed on its own. Change these rows with a query."),
                recovery: nil,
                underlying: nil
            )
        }
    }

    static func error(
        table: String,
        schema: String?,
        key: [(column: String, value: String)],
        columns: [ColumnInfo],
        type: DatabaseType,
        driver: any DatabaseDriver
    ) async -> AppError? {
        guard SQLBuilder.keyMatchesEitherWay(key, columns: columns, type: type) else { return nil }
        let query = SQLBuilder.buildKeyMatchCount(
            table: table, schema: schema, key: key, columns: columns, type: type, driver: driver
        )
        let count: Int
        do {
            let result = try await driver.execute(query: query)
            count = result.rows.first?.first.flatMap { $0 }.flatMap { Int($0) } ?? 0
        } catch {
            return ErrorClassifier.classify(error, context: ErrorContext(operation: "checkRowKey", databaseType: type))
        }
        guard count > 1 else { return nil }
        return AppError(
            category: .query,
            title: String(localized: "Key Matches Several Rows"),
            message: String(localized: "More than one row reads as this key, because a SQLite column with no type keeps a number and the same text apart. Change these rows with a query."),
            recovery: nil,
            underlying: nil
        )
    }
}
