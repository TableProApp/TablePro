import TableProDatabase
import TableProPluginKit

// An engine that checks each row as it is deleted or written, and so refuses to empty a table whose rows point at one
// another, or to take a row ahead of the one it points at.
nonisolated protocol SelfReferenceReplacing: DatabaseDriver {
    // Nil where no key of the table points back at it, or the session does not check keys.
    func selfReference(of table: String, database: String?) async throws -> SelfReferencingTable?
    // Nil where the session cannot stop checking keys.
    func relaxForeignKeys() async throws -> PluginSessionScope?
    func restoreForeignKeys(_ scope: PluginSessionScope) async throws
}

nonisolated struct SelfReferencingTable: Equatable, Sendable {
    nonisolated struct KeyCheck: Equatable, Sendable {
        let constraint: String
        // Counts the rows that point at nothing.
        let sql: String
    }

    // Set to NULL before the rows are deleted. Empty where nothing holds the delete, or none of them takes a NULL.
    let clearableColumns: [String]
    // Every key of the table, since the checks go off for all of them.
    let keyChecks: [KeyCheck]
}
