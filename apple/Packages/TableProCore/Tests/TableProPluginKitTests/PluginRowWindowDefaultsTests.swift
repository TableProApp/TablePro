import Foundation
import TableProPluginKit
import Testing

private final class DialectSpellingDriver: PluginDatabaseDriver, @unchecked Sendable {
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }

    func connect() async throws {}
    func disconnect() {}
    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] { [] }
    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] { [] }
    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] { [] }
    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] { [] }
    func fetchTableDDL(table: String, schema: String?) async throws -> String { "" }
    func fetchViewDefinition(view: String, schema: String?) async throws -> String { "" }
    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        PluginTableMetadata(tableName: table)
    }
    func fetchDatabases() async throws -> [String] { [] }
    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        PluginDatabaseMetadata(name: database)
    }
}

private final class ReleaseSpellingDriver: PluginDatabaseDriver, @unchecked Sendable {
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }

    func connect() async throws {}
    func disconnect() {}
    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] { [] }
    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] { [] }
    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] { [] }
    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] { [] }
    func fetchTableDDL(table: String, schema: String?) async throws -> String { "" }
    func fetchViewDefinition(view: String, schema: String?) async throws -> String { "" }
    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        PluginTableMetadata(tableName: table)
    }
    func fetchDatabases() async throws -> [String] { [] }
    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        PluginDatabaseMetadata(name: database)
    }

    func windowedStatement(_ statement: String, columns: [String], limit: Int, offset: Int) -> String? {
        "\(statement) WINDOW \(columns.joined(separator: ",")) \(offset) \(limit)"
    }

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        guard case .reorderColumns = operation else { return nil }
        return "This release cannot change the column order."
    }
}

struct PluginRowWindowDefaultsTests {
    @Test("A driver built before windowed statements existed leaves the row limit to the dialect")
    func windowedStatementDefaultsToNone() {
        let driver: any PluginDatabaseDriver = DialectSpellingDriver()
        #expect(driver.windowedStatement("SELECT * FROM t", columns: [], limit: 10, offset: 0) == nil)
        #expect(driver.windowedStatement("SELECT * FROM t", columns: ["ID", "NAME"], limit: 10, offset: 20) == nil)
    }

    @Test("A driver's own spelling is what the host reaches through the protocol")
    func windowedStatementIsARequirement() {
        let driver: any PluginDatabaseDriver = ReleaseSpellingDriver()
        #expect(
            driver.windowedStatement("SELECT * FROM t", columns: ["ID", "NAME"], limit: 10, offset: 20)
                == "SELECT * FROM t WINDOW ID,NAME 20 10"
        )
    }

    @Test("A driver built before the reorder question existed refuses no reorder")
    func reorderRefusalDefaultsToNone() {
        let driver: any PluginDatabaseDriver = DialectSpellingDriver()
        #expect(driver.schemaOperationRefusal(.reorderColumns) == nil)
    }

    @Test("A driver can refuse a reorder without refusing anything else")
    func reorderRefusalIsTheDriversOwn() {
        let driver: any PluginDatabaseDriver = ReleaseSpellingDriver()
        #expect(driver.schemaOperationRefusal(.reorderColumns) == "This release cannot change the column order.")
        #expect(driver.schemaOperationRefusal(.renameCheckConstraint(from: "a", to: "b")) == nil)
    }
}
