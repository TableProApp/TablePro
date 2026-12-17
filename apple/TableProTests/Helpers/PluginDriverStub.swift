import Foundation
import TableProPluginKit

// A protocol, not a base class: a base class binds each requirement it leaves out to the PluginKit default, so a
// subclass's version of it would never be called.
protocol PluginDriverStub: PluginDatabaseDriver {}

extension PluginDriverStub {
    func connect() async throws {}
    func disconnect() {}
    func execute(query: String) async throws -> PluginQueryResult { .empty }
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

// Answers `windowedStatement` as a driver that knows its server's release does, spelled so a case reads back every
// input. `windows: false` is a driver that leaves the window to the app.
final class WindowingDriverStub: PluginDriverStub, @unchecked Sendable {
    private let windows: Bool
    private let injects: Bool

    init(windows: Bool = true, injects: Bool = false) {
        self.windows = windows
        self.injects = injects
    }

    static func window(_ statement: String, columns: [String] = [], limit: Int, offset: Int = 0) -> String {
        "WINDOW(\(statement)) COLUMNS(\(columns.joined(separator: ", "))) ROWS \(offset + 1)-\(offset + limit)"
    }

    func quoteIdentifier(_ name: String) -> String { "\"\(name)\"" }

    func windowedStatement(_ statement: String, columns: [String], limit: Int, offset: Int) -> String? {
        windows ? Self.window(statement, columns: columns, limit: limit, offset: offset) : nil
    }

    func injectRowLimit(_ sql: String, limit: Int) -> String? {
        injects ? "\(sql) LIMIT \(limit)" : nil
    }
}
