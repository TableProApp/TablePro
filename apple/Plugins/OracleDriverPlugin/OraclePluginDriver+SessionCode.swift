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

    // Whether the statement may call a function, fire a trigger or read a view that moves the schema, by the catalog of
    // the schema it runs in. Only a read the server refused on a session that is still open leaves it usable; a
    // timeout, a Stop or a lost connection is the statement's failure too, so it never runs on a session redialed
    // under it. ORA-00028 and ORA-00600 come back as refusals that closed the connection.
    func mayRunSchemaMovingCode(_ query: String) async throws -> Bool {
        let catalog: SQLSessionCodeCatalog
        do {
            catalog = try await codeCatalog.catalog(forSchema: currentSchema) {
                try await rawQuery(Self.codeCatalogQuery).rows.map { row in row.map(\.stringValue) }
            }
        } catch let error as OraclePluginError {
            guard case .queryFailed = error.core, core?.isConnected == true else { throw error }
            return true
        }
        return Self.statementReadings.distinct(for: query).contains { grammar in
            catalog.reach(of: query, grammar: grammar).runsCode
        }
    }

    // A failed statement may have run its DDL before the error.
    func forgetCodeCatalogIfChanged(by query: String) {
        let head = SQLStatementRowLimit.leadingKeyword(query, grammar: Self.statementReadings.execution)
        guard SQLSessionCodeCatalog.mayChange(afterStatementHeadedBy: head) else { return }
        codeCatalog.forgetAll()
    }
}
