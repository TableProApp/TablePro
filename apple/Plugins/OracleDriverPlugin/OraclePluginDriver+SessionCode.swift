//
//  OraclePluginDriver+SessionCode.swift
//  OracleDriverPlugin
//

import Foundation
import TableProOracleCore
import TableProSQLGrammar

nonisolated extension OraclePluginDriver {
    static let codeCatalogQuery = SQLSessionCodeCatalog.query(
        forDatabaseTypeId: OraclePlugin.databaseTypeId, systemSchemas: OraclePlugin.systemDatabaseNames
    )

    private static let statementReadings = SQLLexicalReadings.resolve(
        databaseTypeId: OraclePlugin.databaseTypeId, declared: nil, session: nil
    )

    // Host cleanup after a Stop runs in the cancelled task and has to reach the server, so it skips the catalog and is
    // read back. A Stop that lands during the catalog read stops the statement, which oracle-nio would otherwise send
    // from the cancelled task.
    func followsSchema(of query: String) async throws -> Bool {
        guard !Task.isCancelled else { return true }
        let follows = try await mayRunSchemaMovingCode(query)
        try Task.checkCancellation()
        return follows
    }

    // Whether the statement may call a function, fire a trigger or read a view that moves the schema, by the catalog of
    // the schema it runs in. Only a read the server refused on a session that is still open leaves it usable; a
    // timeout, a Stop or a lost connection is the statement's failure too, so it never runs on a session redialed
    // under it. ORA-00028 and ORA-00600 come back as refusals that closed the connection. A closed session is never
    // redialed for the catalog: the statement's own redial reports a schema it could not restore.
    private func mayRunSchemaMovingCode(_ query: String) async throws -> Bool {
        let readings = Self.statementReadings.distinct(for: query)
        guard readings.contains(where: { SQLSessionCodeCatalog.mayReachCode(query, grammar: $0) }) else { return false }
        guard core?.isConnected == true else { return true }
        let catalog: SQLSessionCodeCatalog
        do {
            catalog = try await codeCatalog.catalog(forSchema: currentSchema) {
                let result = try await rawQuery(Self.codeCatalogQuery)
                guard !result.isTruncated else { throw CatalogTruncated() }
                return result.rows.map { row in row.map(\.stringValue) }
            }
        } catch is CatalogTruncated {
            return true
        } catch let error as OraclePluginError {
            guard case .queryFailed = error.core, core?.isConnected == true else { throw error }
            return true
        }
        return readings.contains { grammar in catalog.reach(of: query, grammar: grammar).runsCode }
    }

    private struct CatalogTruncated: Error {}

    // A failed statement may have run its DDL before the error.
    func forgetCodeCatalogIfChanged(by query: String) {
        let head = SQLStatementRowLimit.leadingKeyword(query, grammar: Self.statementReadings.execution)
        guard SQLSessionCodeCatalog.mayChange(afterStatementHeadedBy: head) else { return }
        codeCatalog.forgetAll()
    }
}
