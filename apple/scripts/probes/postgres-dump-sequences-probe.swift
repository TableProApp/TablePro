import Foundation
@testable import ProbeDriver
@testable import ProbeSQLExport
import TableProPluginKit

// Dumps the objects one spec names through the real driver and SQL export plugin, for check-postgres-dump-sequences.sh
// to restore. A spec is `schema.name:kind:SDT` joined by commas, with `-` for an option left off (Structure, Drop,
// Data) and kind `table` or `sequence`.
final class ProbeExportSource: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId = "PostgreSQL"
    let driver: PostgreSQLPluginDriver
    let readsSchemas: Bool

    init(driver: PostgreSQLPluginDriver, readsSchemas: Bool) {
        self.driver = driver
        self.readsSchemas = readsSchemas
    }

    var bulkReads: PluginExportBulkReads { readsSchemas ? driver.exportBulkReads : [] }
    var tableDDLIncludesForeignKeys: Bool { driver.tableDDLIncludesForeignKeys }
    var supportsCascadeDrop: Bool { true }

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        driver.streamRows(query: "SELECT * FROM \(driver.quoteIdentifier(databaseName)).\(driver.quoteIdentifier(table))")
    }

    // As the app's adapter reads them, so a parent's rows leave its children's out and a child waits for its parent.
    func streamRows(
        for object: PluginExportTable,
        excludingDescendants descendants: [PluginExportTable]?
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let name = { (table: PluginExportTable) in
            "\(self.driver.quoteIdentifier(table.databaseName)).\(self.driver.quoteIdentifier(table.name))"
        }
        guard let source = driver.rowSource(of: name(object), excludingDescendants: descendants?.map(name)) else {
            return streamRows(table: object.name, databaseName: object.databaseName)
        }
        let condition = source.condition.map { " WHERE \($0)" } ?? ""
        return driver.streamRows(query: "SELECT * FROM \(source.from)\(condition)")
    }

    func fetchAllTableInheritance(databaseName: String) async throws -> [String: PluginTableInheritance] {
        try await driver.fetchAllTableInheritance(schema: databaseName)
    }

    func execute(query: String) async throws -> PluginQueryResult { try await driver.execute(query: query) }
    func quoteIdentifier(_ identifier: String) -> String { driver.quoteIdentifier(identifier) }
    func escapeStringLiteral(_ value: String) -> String { driver.escapeStringLiteral(value) }
    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? { nil }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        try await driver.fetchTableDDL(table: table, schema: databaseName)
    }

    func fetchObjectDDL(_ object: PluginExportTable) async throws -> String {
        switch object.kind {
        case .view, .materializedView:
            return try await driver.fetchViewDefinition(view: object.name, schema: object.databaseName)
        case .sequence:
            guard let sequence = try await fetchSequence(object) else {
                throw PluginObjectSourceError.unsupported(object.name)
            }
            return sequence.ddl
        default:
            return try await driver.fetchTableDDL(table: object.name, schema: object.databaseName)
        }
    }

    func fetchSequence(_ object: PluginExportTable) async throws -> PluginSequenceInfo? {
        try await driver.fetchSequences(schema: object.databaseName).first { $0.name.utf8.elementsEqual(object.name.utf8) }
    }

    func dropStatement(for object: PluginExportTable) -> String? {
        guard [.table, .view, .materializedView].contains(object.kind) else { return nil }
        return driver.generateDropRelationSQL(name: object.name, kind: object.kind, schema: object.databaseName)
    }

    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
        try await driver.fetchColumns(table: table, schema: databaseName)
    }

    func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] {
        try await driver.fetchAllColumnsForExport(schema: databaseName)
    }

    func fetchForeignKeys(table: String, databaseName: String) async throws -> [PluginForeignKeyInfo] {
        try await driver.fetchForeignKeys(table: table, schema: databaseName)
    }

    func fetchAllForeignKeys(databaseName: String) async throws -> [String: [PluginForeignKeyInfo]] {
        try await driver.fetchAllForeignKeysForExport(schema: databaseName)
    }

    func fetchIndexDDL(table: String, databaseName: String) async throws -> [String] {
        try await driver.fetchIndexDDL(table: table, schema: databaseName)
    }

    func fetchCommentDDL(table: String, databaseName: String) async throws -> [String] {
        try await driver.fetchCommentDDL(table: table, schema: databaseName)
    }

    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo] {
        try await driver.fetchDependentSequencesForExport(table: table, schema: databaseName)
    }

    func fetchDependentTypes(table: String, databaseName: String) async throws -> [PluginEnumTypeInfo] {
        try await driver.fetchDependentTypesForExport(table: table, schema: databaseName)
    }

    func fetchAllIndexDDL(databaseName: String) async throws -> [String: [String]] {
        try await driver.fetchAllIndexDDL(schema: databaseName)
    }

    func fetchAllCommentDDL(databaseName: String) async throws -> [String: [String]] {
        try await driver.fetchAllCommentDDL(schema: databaseName)
    }

    func fetchAllDependentSequences(databaseName: String) async throws -> [String: [PluginSequenceInfo]] {
        try await driver.fetchAllDependentSequences(schema: databaseName)
    }

    func fetchAllDependentTypes(databaseName: String) async throws -> [String: [PluginEnumTypeInfo]] {
        try await driver.fetchAllDependentTypes(schema: databaseName)
    }

    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? {
        try await driver.openSessionScope(for: purpose)
    }

    func closeSessionScope(_ scope: PluginSessionScope) async throws {
        try await driver.closeSessionScope(scope)
    }
}

@main
enum DumpSequencesProbe {
    static func main() async {
        let arguments = CommandLine.arguments
        guard arguments.count >= 8 else {
            FileHandle.standardError.write(Data("usage: probe host port user database spec table|schema out-file\n".utf8))
            exit(2)
        }
        let driver = PostgreSQLPluginDriver(config: DriverConnectionConfig(
            host: arguments[1],
            port: Int(arguments[2]) ?? 5_432,
            username: arguments[3],
            password: ProcessInfo.processInfo.environment["PGPASSWORD"] ?? "",
            database: arguments[4]
        ))
        do {
            let objects = try arguments[5].split(separator: ",").map { try object(String($0)) }
            try await driver.connect()
            let plugin = SQLExportPlugin()
            plugin.settings = SQLExportOptions()
            let result = try await plugin.export(
                tables: objects,
                dataSource: ProbeExportSource(driver: driver, readsSchemas: arguments[6] == "schema"),
                destination: URL(fileURLWithPath: arguments[7]),
                progress: PluginExportProgress(progress: Progress(totalUnitCount: 1))
            )
            for warning in result.warnings { print("warning: \(warning)") }
            driver.disconnect()
        } catch {
            print("error: \(error)")
            exit(2)
        }
    }

    static func object(_ spec: String) throws -> PluginExportTable {
        let parts = spec.split(separator: ":").map(String.init)
        guard parts.count == 3, let dot = parts[0].firstIndex(of: "."), parts[2].count == 3 else {
            throw PluginObjectSourceError.unsupported(spec)
        }
        let schema = String(parts[0][..<dot])
        let name = String(parts[0][parts[0].index(after: dot)...])
        let options = parts[2].map { $0 != "-" }
        let kind: PluginExportObjectKind = parts[1] == "sequence" ? .sequence : .table
        return PluginExportTable(
            name: name, databaseName: schema, tableType: kind == .sequence ? "S" : "r",
            optionValues: options, schema: schema, kind: kind
        )
    }
}
