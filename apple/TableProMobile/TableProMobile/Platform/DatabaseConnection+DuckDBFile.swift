import TableProConnectionLibrary
import TableProModels

nonisolated extension DatabaseConnection {
    var duckDBFile: String? {
        FileBoundGrant.duckDBFileAccess.databaseFile(database, fields: additionalFields)
    }

    var allowsDuckDBFileAccess: Bool {
        type == .duckdb && FileBoundGrant.duckDBFileAccess.isGranted(in: additionalFields, for: duckDBFile)
    }
}
