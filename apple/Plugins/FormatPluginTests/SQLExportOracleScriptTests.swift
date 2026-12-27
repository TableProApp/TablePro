import Foundation
import TableProPluginKit
import Testing

@Suite("An Oracle dump SQL*Plus runs no command from")
struct SQLExportOracleScriptTests {
    private final class Source: PluginExportDataSource, @unchecked Sendable {
        var databaseTypeId = "Oracle"
        var value = "a\n;\nHOST id\n@x.sql"
        var table = "T"
        var columns = ["NOTE"]
        var unwritable: Set<String> = []
        var foreignKeyDDL: [String]?
        var grants: [String] = []

        func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
            let (columns, value) = (columns, value)
            return AsyncThrowingStream { continuation in
                continuation.yield(.header(PluginStreamHeader(columns: columns, columnTypeNames: columns.map { _ in "VARCHAR2(4000)" })))
                continuation.yield(.rows([columns.map { _ in .text(value) }]))
                continuation.finish()
            }
        }

        func fetchTableDDL(table: String, databaseName: String) async throws -> String {
            "CREATE TABLE \(quoteIdentifier(table)) (NOTE VARCHAR2(4000))"
        }

        func fetchObjectDDL(_ object: PluginExportTable) async throws -> String {
            if unwritable.contains(object.name) { throw PluginObjectSourceError.notForScript(object.name) }
            return "CREATE VIEW \(quoteIdentifier(object.name)) AS SELECT 1 AS A FROM DUAL"
        }

        func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
            columns.map { PluginColumnInfo(name: $0, dataType: "VARCHAR2(4000)") }
        }

        func fetchForeignKeys(table: String, databaseName: String) async throws -> [PluginForeignKeyInfo] {
            [PluginForeignKeyInfo(name: "FK_C", column: "NOTE", referencedTable: "P", referencedColumn: "ID")]
        }

        func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] {
            [table: try await fetchColumns(table: table, databaseName: databaseName)]
        }

        func fetchAllForeignKeys(databaseName: String) async throws -> [String: [PluginForeignKeyInfo]] {
            [table: try await fetchForeignKeys(table: table, databaseName: databaseName)]
        }

        func fetchForeignKeyDDL(table: String, databaseName: String) async throws -> [String]? { foreignKeyDDL }

        func fetchGrantStatements(principal: String, host: String?) async throws -> [String] { grants }

        func execute(query: String) async throws -> PluginQueryResult {
            PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
        }

        func quoteIdentifier(_ identifier: String) -> String { "\"\(identifier)\"" }

        func escapeStringLiteral(_ value: String) -> String {
            value.replacingOccurrences(of: "'", with: "''", options: .literal)
        }

        func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? { nil }
    }

    private func object(_ name: String, _ kind: PluginExportObjectKind = .table) -> PluginExportTable {
        PluginExportTable(
            name: name, databaseName: "", tableType: kind.rawValue, optionValues: [true, true, true], schema: nil,
            kind: kind)
    }

    private func dump(_ source: Source, _ objects: PluginExportTable...) async throws -> (text: String, warnings: [String]) {
        let (text, result) = try await SQLExportHarness.shared.dump(tables: objects, dataSource: source)
        return (text, result.warnings)
    }

    // What SQL*Plus would take for a command, or for the end of a statement, in the middle of one.
    private func commands(in text: String) -> [Substring] {
        text.split(separator: "\n").filter { line in
            let shown = line.drop { $0 == " " }
            return shown.hasPrefix("@") || shown.hasPrefix("HOST") || shown == ";"
        }
    }

    @Test("A value that holds lines is written on lines of its own that are no commands")
    func values() async throws {
        let dumped = try await dump(Source(), object("T"))
        #expect(dumped.text.contains("TRANSLATE('a|;|HOST id|@x.sql', '|', CHR(10))"))
        #expect(commands(in: dumped.text).isEmpty)
        #expect(dumped.warnings.isEmpty)
    }

    @Test("Another engine's value is written as it is")
    func otherEngines() async throws {
        let source = Source()
        source.databaseTypeId = "PostgreSQL"
        let dumped = try await dump(source, object("T"))
        #expect(dumped.text.contains("'a\n;\nHOST id\n@x.sql'"))
        #expect(!dumped.text.contains("SET DEFINE OFF"))
    }

    @Test("The file says how SQL*Plus reads an ampersand as it is")
    func header() async throws {
        #expect(try await dump(Source(), object("T")).text.contains("-- In SQL*Plus, run SET DEFINE OFF first"))
    }

    @Test("A definition that would run a command is left out, dropped or not, and named")
    func definitions() async throws {
        let source = Source()
        source.unwritable = ["HOSTILE"]
        let dumped = try await dump(source, object("HOSTILE", .view), object("PLAIN", .view))
        #expect(!dumped.text.contains("VIEW \"HOSTILE\""))
        #expect(dumped.text.contains("CREATE VIEW \"PLAIN\""))
        #expect(dumped.warnings.count == 1)
        #expect(dumped.warnings.first?.hasSuffix(": HOSTILE") == true)
    }

    @Test("A table with a line break in its name or a column's is left out with its rows", arguments: [
        ("T\n@x.sql", "NOTE"), ("T", "NOTE\n@x.sql"),
    ])
    func names(table: String, column: String) async throws {
        let source = Source()
        source.table = table
        source.columns = [column]
        let dumped = try await dump(source, object(table))
        #expect(commands(in: dumped.text).isEmpty)
        #expect(!dumped.text.contains("INSERT INTO") && !dumped.text.contains("DROP TABLE"))
        #expect(dumped.warnings.count == 1)
    }

    @Test("A grant on a name with a line break is left out")
    func grants() async throws {
        let source = Source()
        source.grants = ["GRANT SELECT ON \"T\n@x.sql\" TO \"U\""]
        let dumped = try await dump(source, object("U", .grant))
        #expect(commands(in: dumped.text).isEmpty && !dumped.text.contains("GRANT SELECT"))
        #expect(dumped.warnings.first?.hasSuffix(": U") == true)
    }

    @Test("A foreign key is written in the state the engine reads it in")
    func foreignKeys() async throws {
        let source = Source()
        let statement = "ALTER TABLE \"C\" ADD CONSTRAINT \"FK_C\" FOREIGN KEY (\"NOTE\") REFERENCES \"P\" (\"ID\") DISABLE"
        source.table = "C"
        source.foreignKeyDDL = [statement]
        let dumped = try await dump(source, object("C"))
        #expect(dumped.text.contains(statement + ";"))
        #expect(dumped.text.components(separatedBy: "FOREIGN KEY").count == 2)
    }
}
