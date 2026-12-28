import Foundation

// Counts the rows of a table that point at nothing through one of its keys, for rows written with the checks off.
nonisolated enum BrokenForeignKeyRows {
    // A key with any column NULL holds nothing, the way MATCH SIMPLE reads it.
    static func countStatement(
        child: String,
        parent: String,
        columns: [(column: String, referenced: String)],
        quote: (String) -> String
    ) -> String {
        let present = columns.map { "c.\(quote($0.column)) IS NOT NULL" }.joined(separator: " AND ")
        let matches = columns.map { "p.\(quote($0.referenced)) = c.\(quote($0.column))" }.joined(separator: " AND ")
        return "SELECT COUNT(*) FROM \(child) c WHERE \(present) AND NOT EXISTS (SELECT 1 FROM \(parent) p WHERE \(matches))"
    }
}

nonisolated struct BrokenForeignKeyError: LocalizedError, Equatable {
    let table: String
    let constraint: String

    var errorDescription: String? {
        String(format: String(localized: "Rows in %1$@ break the foreign key %2$@."), table, constraint)
    }
}
