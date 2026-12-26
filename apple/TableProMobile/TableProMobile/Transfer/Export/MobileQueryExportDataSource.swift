import Foundation
import TableProDatabase
import TableProModels
import TableProPluginKit
import TableProSQLGrammar

// A read statement run again for every row it returns, as macOS `StreamingQueryExportDataSource` does for a result
// larger than the grid holds.
nonisolated final class MobileQueryExportDataSource: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId: String
    let lexicalFeatures: SQLLexicalFeatures

    private let select: ExportSelect
    private let driver: any DatabaseDriver
    private let databaseType: DatabaseType
    private let readOnly: Bool
    private let skipsSnapshotStatements: Bool
    private let columnCatalog: Result<any MobileExportCatalog, any Error>?
    private let unreadableText: UnreadableTextTally

    init(
        select: ExportSelect,
        driver: any DatabaseDriver,
        databaseType: DatabaseType,
        readOnly: Bool,
        skipsSnapshotStatements: Bool = false,
        columnCatalog: Result<any MobileExportCatalog, any Error>? = nil,
        unreadableText: UnreadableTextTally = UnreadableTextTally(holdsUnreadableText: nil)
    ) {
        self.columnCatalog = columnCatalog
        self.unreadableText = unreadableText
        self.select = select
        self.driver = driver
        self.databaseType = databaseType
        self.readOnly = readOnly
        self.skipsSnapshotStatements = skipsSnapshotStatements
        self.databaseTypeId = databaseType.rawValue
        self.lexicalFeatures = SQLLexicalReadings.resolve(
            databaseTypeId: databaseType.rawValue, declared: nil, session: driver.settledLexicalFacts
        ).execution.pluginFeatures
    }

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        rows(table: table) { $0.exportRows(query: select.statement(on: $0), readOnly: readOnly) }
    }

    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard object.addedSelectItems.isEmpty else {
            return rows(table: object.name) {
                $0.exportRows(query: select.statement(on: $0, adding: object.addedSelectItems), readOnly: readOnly)
            }
        }
        guard object.readsValueTypes else {
            return streamRows(table: object.name, databaseName: object.databaseName)
        }
        return rows(table: object.name) {
            $0.exportRowsWithValueTypes(query: select.statement(on: $0), readOnly: readOnly)
        }
    }

    private func rows(
        table: String,
        reading read: (any ExportRowStreaming) -> AsyncThrowingStream<PluginStreamElement, Error>
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let rows = driver as? any ExportRowStreaming else {
            return MobileExportStreams.failing(DatabaseDriverCapabilityError.unsupported(.exportRows))
        }
        return unreadableText.counting(read(rows), table: table)
    }

    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? {
        nil
    }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        ""
    }

    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
        guard let columnCatalog else { return [] }
        return try await columnCatalog.get().fetchColumns(table: table, databaseName: databaseName)
    }

    func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] {
        guard let columnCatalog else { return [:] }
        return try await columnCatalog.get().fetchAllColumns(databaseName: databaseName)
    }

    // The rows' table's own sequences, so the restore settles one another table shares past these rows too.
    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo] {
        guard let columnCatalog else { return [] }
        return try await columnCatalog.get().fetchDependentSequences(table: table, databaseName: databaseName)
    }

    func execute(query: String) async throws -> PluginQueryResult {
        try await MobileExportStreams.execute(
            query, on: driver, readOnly: readOnly, skipsTransactionStatements: skipsSnapshotStatements
        )
    }

    func quoteIdentifier(_ identifier: String) -> String {
        SQLBuilder.quoteIdentifier(identifier, for: databaseType)
    }

    func escapeStringLiteral(_ value: String) -> String {
        ClipboardExporter.literalBody(value, databaseType: databaseType, driver: driver)
    }
}

nonisolated enum MobileExportStreams {
    static func failing<Element>(_ error: any Error) -> AsyncThrowingStream<Element, Error> {
        AsyncThrowingStream { $0.finish(throwing: error) }
    }

    // A snapshot statement is dropped where it cannot run: at Read-Only, and on a session that holds the user's own
    // transaction, whose COMMIT would end that transaction.
    static func execute(
        _ query: String,
        on driver: any DatabaseDriver,
        readOnly: Bool,
        skipsTransactionStatements: Bool
    ) async throws -> PluginQueryResult {
        if readOnly || skipsTransactionStatements, ExportSnapshotStatements.isTransactionStatement(query) {
            return ExportSnapshotStatements.noResult
        }
        if let catalog = driver as? any CatalogQuerying, !readOnly {
            return try await catalog.catalogQuery(query)
        }
        if let rows = driver as? any ExportRowStreaming {
            return try await collect(rows.exportRows(query: query, readOnly: readOnly))
        }
        let result = try await driver.execute(query: query)
        return PluginQueryResult(
            columns: result.columns.map(\.name),
            columnTypeNames: result.columns.map(\.typeName),
            rows: result.rows.map { $0.map(PluginCellValue.fromOptional) },
            rowsAffected: result.rowsAffected,
            executionTime: result.executionTime
        )
    }

    static func collect(_ stream: AsyncThrowingStream<PluginStreamElement, Error>) async throws -> PluginQueryResult {
        var columns: [String] = []
        var typeNames: [String] = []
        var rows: [[PluginCellValue]] = []
        for try await element in stream {
            switch element {
            case .header(let header):
                columns = header.columns
                typeNames = header.columnTypeNames
            case .rows(let batch):
                rows.append(contentsOf: batch)
            }
        }
        return PluginQueryResult(columns: columns, columnTypeNames: typeNames, rows: rows, rowsAffected: 0, executionTime: 0)
    }

    // The first cell of the first row as a count, from a statement read the way the export reads its rows.
    static func count(_ query: String, on driver: any DatabaseDriver, readOnly: Bool) async throws -> Int? {
        let result: PluginQueryResult
        if let rows = driver as? any ExportRowStreaming {
            result = try await collect(rows.exportRows(query: query, readOnly: readOnly))
        } else {
            result = try await execute(query, on: driver, readOnly: readOnly, skipsTransactionStatements: false)
        }
        guard let cell = result.rows.first?.first?.asText?.trimmingCharacters(in: .whitespaces) else { return nil }
        return Int(cell) ?? Double(cell).flatMap { Int(exactly: $0.rounded()) }
    }
}
