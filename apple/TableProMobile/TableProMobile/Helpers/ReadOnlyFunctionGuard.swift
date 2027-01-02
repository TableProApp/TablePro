import Foundation
import TableProDatabase
import TableProModels
import TableProSQLGrammar
import TableProSQLVocabulary

// In the engine's read-only mode the server refuses what a function writes inside the transaction. Without it, at
// Read-Only a call off the built-in list, on an engine whose functions can write, cannot be told from a write and is
// refused like one.
nonisolated enum ReadOnlyFunctionGuard {
    static func refuses(
        _ sql: String,
        databaseType: DatabaseType,
        level: SafeModeLevel,
        enforcesReadOnlyMode: Bool,
        session: SQLSessionLexicalFacts? = nil
    ) -> Bool {
        let typeId = databaseType.rawValue
        guard level.blocksWrites, !enforcesReadOnlyMode,
              SQLReadOnlyFunctionCalls.queryFunctionsCanWrite.contains(typeId) else { return false }
        return SQLReadOnlyFunctionCalls.callsUnlistedFunction(
            sql,
            databaseTypeId: typeId,
            readings: SQLLexicalReadings.resolve(databaseTypeId: typeId, declared: nil, session: session),
            typeNames: SQLEngineVocabulary.curated(forDatabaseTypeId: typeId)?.dataTypes ?? []
        )
    }

    // A write never reaches the driver at Read-Only, so only a read asks the session. One holding a transaction or a
    // table lock runs as it is, and MySQL with autocommit off always holds a transaction.
    static func runsInReadOnlyMode(writes: Bool, level: SafeModeLevel, driver: any DatabaseDriver) async -> Bool {
        guard !writes, level.blocksWrites else { return false }
        return await driver.entersReadOnlyMode()
    }

    static let callableCatalog = SQLCallableCatalogCache()

    // Oracle calls a function named without parentheses once the name is not a column in scope, so the session's own
    // catalog says which names call. A catalog that cannot be read leaves the name unexplained, and it counts as a call.
    static func refusesBareName(
        _ sql: String,
        databaseType: DatabaseType,
        level: SafeModeLevel,
        connectionId: UUID,
        schema: String?,
        read: @escaping SQLCallableCatalogCache.Reader
    ) async -> Bool {
        let typeId = databaseType.rawValue
        guard level.blocksWrites, SQLBareNameCalls.engines.contains(typeId) else { return false }
        let reading = SQLBareNameCalls.read(
            sql,
            databaseTypeId: typeId,
            readings: SQLLexicalReadings.resolve(databaseTypeId: typeId, declared: nil, session: nil)
        )
        guard !reading.namesNothing else { return false }
        let calls = try? await callableCatalog.callsFunction(
            reading, connectionId: connectionId, schema: schema, read: read
        )
        return calls ?? true
    }
}
