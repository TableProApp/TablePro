//
//  DatabaseConnectionOpenedFileTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// Windows, Linux and iOS keep a DuckDB connection's file in `database` alone. Backup, Restore and a Finder open of the
// same file all read it through these members.
@MainActor
struct DatabaseConnectionOpenedFileTests {
    private static let file = "/data/sales.duckdb"
    private let field = LocalFilePathField.additionalField("duckdbFilePath")

    private func duckDB(_ fields: [String: String] = [:], database: String = file) -> DatabaseConnection {
        DatabaseConnection(name: "Sales", database: database, type: .duckdb, additionalFields: fields)
    }

    @Test("A DuckDB file only `database` names is found")
    func databaseNamesTheFile() {
        #expect(duckDB().localFilePath(in: field) == Self.file)
        #expect(duckDB(["duckdbFilePath": ""]).localFilePath(in: field) == Self.file)
        #expect(NativeDumpService.localFilePath(for: duckDB()) == Self.file)
        #expect(duckDB().localDatabaseFiles == [Self.file])
    }

    @Test("The Mac's own field wins over `database`")
    func ownFieldWins() {
        let connection = duckDB(["duckdbFilePath": "/data/mac.duckdb"])
        #expect(connection.localFilePath(in: field) == "/data/mac.duckdb")
        #expect(connection.localDatabaseFiles == ["/data/mac.duckdb"])
    }

    @Test("A connection on a server or MotherDuck opens no file it kept from before", arguments: ["remote", "motherduck"])
    func serverModesOpenNoFile(mode: String) {
        let connection = duckDB(["duckdbMode": mode, "duckdbFilePath": "/data/mac.duckdb"])
        #expect(connection.localFilePath(in: field).isEmpty)
        #expect(NativeDumpService.localFilePath(for: connection) == nil)
        #expect(connection.localDatabaseFiles.isEmpty)
    }

    @Test("libSQL opens only the file its own field names")
    func libSQLHasNoFallback() {
        let connection = DatabaseConnection(
            name: "Edge", database: "/data/edge.db", type: .libsql, additionalFields: ["libsqlMode": "local"]
        )
        #expect(connection.localFilePath(in: .additionalField("libsqlFilePath")).isEmpty)
        #expect(connection.localDatabaseFiles.isEmpty)
    }
}
