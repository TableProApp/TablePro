//
//  SQLExportContainerPolicy.swift
//  SQLExportPlugin
//

import Foundation
import TableProPluginKit

// A bare DROP in front of a CREATE TABLE that names its schema drops another schema's table.
nonisolated internal struct SQLExportContainerPolicy: Equatable {
    private enum EntryStatement: Equatable {
        case use
        case alterSessionCurrentSchema
        case setSchema
        case database
    }

    private let definitionsNameContainer: Bool
    private let impliedContainer: String?
    // Set where a stored definition names its database as well, which every other statement of the dump leaves out.
    private let databaseNamedIn: SQLExportDefinitionLexer.Lexis?
    private let entryStatement: EntryStatement?
    internal let restoresEveryContainer: Bool

    internal static func forDatabaseType(_ databaseTypeId: String) -> SQLExportContainerPolicy {
        switch databaseTypeId {
        case "MySQL", "MariaDB", "TiDB", "OceanBase", "Databend":
            return SQLExportContainerPolicy(definitionsNameContainer: false, entryStatement: .use)
        case "Oracle":
            return SQLExportContainerPolicy(definitionsNameContainer: true, entryStatement: .alterSessionCurrentSchema)
        case "Dameng":
            return SQLExportContainerPolicy(definitionsNameContainer: true, entryStatement: .setSchema)
        case "Teradata":
            return SQLExportContainerPolicy(definitionsNameContainer: true, entryStatement: .database)
        case "SQL Server", "Cassandra", "ScyllaDB", "ClickHouse", "Spanner":
            return SQLExportContainerPolicy(definitionsNameContainer: true)
        case "Snowflake":
            return SQLExportContainerPolicy(definitionsNameContainer: true, databaseNamedIn: .snowflake)
        case "BigQuery":
            return SQLExportContainerPolicy(definitionsNameContainer: true, databaseNamedIn: .googleSQL)
        case "Trino", "Presto":
            return SQLExportContainerPolicy(definitionsNameContainer: true, databaseNamedIn: .standard)
        case "DuckDB":
            // DuckDB leaves its default schema out of the text it stores.
            return SQLExportContainerPolicy(definitionsNameContainer: true, impliedContainer: "main")
        case "SAP HANA":
            // Its driver sends SET SCHEMA only when its own last one differs, so one in the dump would strand it.
            return SQLExportContainerPolicy(definitionsNameContainer: true, restoresEveryContainer: false)
        default:
            let isPostgres = SqlDialect.from(databaseTypeId: databaseTypeId) == .postgres
            return SQLExportContainerPolicy(definitionsNameContainer: isPostgres, restoresEveryContainer: isPostgres)
        }
    }

    private init(
        definitionsNameContainer: Bool,
        impliedContainer: String? = nil,
        databaseNamedIn: SQLExportDefinitionLexer.Lexis? = nil,
        entryStatement: EntryStatement? = nil,
        restoresEveryContainer: Bool = true
    ) {
        self.definitionsNameContainer = definitionsNameContainer
        self.impliedContainer = impliedContainer
        self.databaseNamedIn = databaseNamedIn
        self.entryStatement = entryStatement
        self.restoresEveryContainer = restoresEveryContainer
    }

    internal func namesContainer(_ container: String, spansContainers: Bool) -> Bool {
        guard !container.isEmpty else { return false }
        return spansContainers || (definitionsNameContainer && container != impliedContainer)
    }

    // A stored definition with its names brought in line with the dump's DROP and INSERT.
    internal func definition(
        _ definition: String,
        of object: PluginExportTable,
        spansContainers: Bool,
        quoteIdentifier: (String) -> String
    ) -> String {
        let isTable = object.kind.carriesRows
        if let databaseNamedIn {
            return SQLExportDefinitionScope.droppingDatabase(from: definition, lexis: databaseNamedIn, inBody: isTable)
        }
        guard spansContainers, let impliedContainer, object.databaseName == impliedContainer else { return definition }
        return SQLExportDefinitionScope.qualifying(definition, with: quoteIdentifier(impliedContainer), inBody: isTable)
    }

    // For the definitions an engine hands back with bare names: views, routines and triggers, and MySQL's tables.
    internal func entryStatement(
        for container: String,
        spansContainers: Bool,
        quoteIdentifier: (String) -> String
    ) -> String? {
        guard let entryStatement, namesContainer(container, spansContainers: spansContainers) else { return nil }
        let name = quoteIdentifier(container)
        switch entryStatement {
        case .use: return "USE \(name)"
        case .alterSessionCurrentSchema: return "ALTER SESSION SET CURRENT_SCHEMA = \(name)"
        case .setSchema: return "SET SCHEMA \(name)"
        case .database: return "DATABASE \(name)"
        }
    }
}
