//
//  QueryResultExportDataSource.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit
import TableProSQLQuoting

final class QueryResultExportDataSource: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId: String

    private let columns: [String]
    private let columnTypeNames: [String]
    // Left out of an INSERT, which cannot set them.
    private let generatedColumns: Set<String>
    private let rows: [[PluginCellValue]]
    private let exportDocuments: [RowExportDocument?]
    // One entry per row, by column; see `PluginQueryResult.valueTypes`.
    private let valueTypes: [[Int: String]]
    // Row index to the row, for rows holding values the page left on the server.
    private let unloadedRows: [Int: UnloadedRow]
    private let fillUnloaded: UnloadedValueFill?
    // A column whose empty cells are values the driver could not read.
    private let unreadableColumn: String?
    private let unreadableText: UnreadableTextTally

    private static let filledChunkSize = 50

    // From the driver, else the engine's dialect: ANSI for an engine that is not ANSI writes a dump that rewrites data.
    private let quoteIdentifierFn: (String) -> String
    private let escapeStringFn: (String) -> String
    let lexicalFeatures: SQLLexicalFeatures

    private static let logger = Logger(subsystem: "com.TablePro", category: "QueryResultExportDataSource")

    private init(
        columns: [String],
        columnTypeNames: [String],
        generatedColumns: Set<String> = [],
        rows: [[PluginCellValue]],
        exportDocuments: [RowExportDocument?] = [],
        valueTypes: [[Int: String]] = [],
        unloadedRows: [Int: UnloadedRow] = [:],
        fillUnloaded: UnloadedValueFill? = nil,
        unreadableColumn: String?,
        unreadableText: UnreadableTextTally = UnreadableTextTally(holdsUnreadableText: nil),
        databaseTypeId: String,
        quoteIdentifier: @escaping (String) -> String,
        escapeStringLiteral: @escaping (String) -> String,
        lexicalFeatures: SQLLexicalFeatures = []
    ) {
        self.databaseTypeId = databaseTypeId
        self.unreadableText = unreadableText
        self.columns = columns
        self.columnTypeNames = columnTypeNames
        self.generatedColumns = generatedColumns
        self.rows = rows
        self.exportDocuments = exportDocuments
        self.valueTypes = valueTypes.contains { !$0.isEmpty } ? valueTypes : []
        self.unloadedRows = unloadedRows
        self.fillUnloaded = fillUnloaded
        self.unreadableColumn = unreadableColumn
        self.quoteIdentifierFn = quoteIdentifier
        self.escapeStringFn = escapeStringLiteral
        self.lexicalFeatures = lexicalFeatures
    }

    convenience init(
        tableRows: TableRows,
        databaseType: DatabaseType,
        driver: DatabaseDriver?,
        fillUnloaded: UnloadedValueFill? = nil,
        selectedRowIDs: Set<RowID>? = nil
    ) {
        let quoting = Self.quoting(for: databaseType, driver: driver)
        let hasUnloaded = tableRows.hasUnloadedValues
        let capacity = selectedRowIDs.map { min($0.count, tableRows.count) } ?? tableRows.count
        var rows: [[PluginCellValue]] = []
        rows.reserveCapacity(capacity)
        var exportDocuments: [RowExportDocument?] = []
        exportDocuments.reserveCapacity(capacity)
        var valueTypes: [[Int: String]] = []
        valueTypes.reserveCapacity(capacity)
        var unloadedRows: [Int: UnloadedRow] = [:]
        let appendRow: (Row) -> Void = { row in
            let outputIndex = rows.count
            rows.append(Array(row.values))
            exportDocuments.append(tableRows.exportDocument(of: row.id))
            valueTypes.append(tableRows.valueTypes(of: row.id))
            if hasUnloaded {
                unloadedRows[outputIndex] = tableRows.unloadedRow(withID: row.id)
            }
        }
        if let selectedRowIDs {
            for position in selectedRowIDs.compactMap({ tableRows.index(of: $0) }).sorted() {
                guard let row = tableRows.materializedRow(at: position) else { continue }
                appendRow(row)
            }
        } else {
            tableRows.forEachRow { _, row in
                appendRow(row)
            }
        }
        self.init(
            columns: tableRows.columns,
            columnTypeNames: Self.columnTypeNames(of: tableRows),
            generatedColumns: tableRows.generatedColumns,
            rows: rows,
            exportDocuments: exportDocuments,
            valueTypes: valueTypes,
            unloadedRows: unloadedRows,
            fillUnloaded: fillUnloaded.map { Self.masking($0, by: tableRows.masks) },
            unreadableColumn: tableRows.unreadableColumn ?? tableRows.store?.unreadableColumn,
            unreadableText: UnreadableTextTally(databaseType: databaseType),
            databaseTypeId: databaseType.rawValue,
            quoteIdentifier: quoting.quoteIdentifier,
            escapeStringLiteral: quoting.escapeStringLiteral,
            lexicalFeatures: quoting.lexicalFeatures
        )
    }

    convenience init(detachedRows tableRows: TableRows, rowIndices: [Int]? = nil, databaseTypeId: String) {
        let selected: [Row]
        if let rowIndices {
            selected = rowIndices.compactMap { tableRows.materializedRow(at: $0) }
        } else {
            var all: [Row] = []
            all.reserveCapacity(tableRows.count)
            tableRows.forEachRow { _, row in all.append(row) }
            selected = all
        }
        let rows = selected.map { Array($0.values) }
        self.init(
            columns: tableRows.columns,
            columnTypeNames: Self.columnTypeNames(of: tableRows),
            rows: rows,
            exportDocuments: selected.map { tableRows.exportDocument(of: $0.id) },
            unreadableColumn: tableRows.unreadableColumn ?? tableRows.store?.unreadableColumn,
            databaseTypeId: databaseTypeId,
            quoteIdentifier: SQLEscaping.quoteIdentifier,
            escapeStringLiteral: SQLEscaping.escapeStringLiteral
        )
    }

    // A value the page left on the server arrives raw, so it takes the same masks as the rows already held.
    private static func masking(_ fill: @escaping UnloadedValueFill, by masks: ColumnMasks) -> UnloadedValueFill {
        guard !masks.isEmpty else { return fill }
        return { rows in
            try await fill(rows).mapValues { cells in
                Dictionary(uniqueKeysWithValues: cells.map { ($0.key, masks.value($0.value, column: $0.key)) })
            }
        }
    }

    private static func columnTypeNames(of tableRows: TableRows) -> [String] {
        tableRows.columnTypes.map { $0.rawType ?? "" }
    }

    private static func quoting(
        for databaseType: DatabaseType,
        driver: DatabaseDriver?
    ) -> (
        quoteIdentifier: (String) -> String,
        escapeStringLiteral: (String) -> String,
        lexicalFeatures: SQLLexicalFeatures
    ) {
        if let driver {
            let features = SQLLexicalResolver.executionFeatures(for: databaseType, session: driver.sessionLexicalState)
            return ({ driver.quoteIdentifier($0) }, { driver.escapeStringLiteral($0) }, features)
        }
        // An engine with no SQL dialect (MongoDB, Redis) reaches this only through a format that writes no SQL.
        guard let dialect = try? resolveSQLDialect(for: databaseType) else {
            logger.warning("No SQL dialect for \(databaseType.rawValue, privacy: .public), quoting as ANSI")
            return (SQLEscaping.quoteIdentifier, SQLEscaping.escapeStringLiteral, [])
        }
        // No session says whether a backslash escapes, so the form no reading of the engine can end early.
        let escapes = SQLLexicalResolver.stringEscapes(for: databaseType)
        var features = SQLLexicalResolver.executionFeatures(for: databaseType, session: nil)
        if escapes.backslashEscapes {
            features.insert(.backslashEscapesInSingleQuotes)
        } else {
            features.remove(.backslashEscapesInSingleQuotes)
        }
        return (
            quoteIdentifierFromDialect(dialect, databaseType: databaseType),
            { SQLQuoting.stringLiteralBody($0, escapes: escapes) },
            features
        )
    }

    // The rows are masked already, so the count is of what the format writes. A result has no table to name.
    var unreadableTextWarnings: [String] {
        unreadableText.warnings(namingTables: false)
    }

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        unreadableText.counting(heldRows(), table: table)
    }

    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let rewrite = UnreadableTextTally.leavingOut(object.unwrittenColumns, then: nil)
        guard object.readsValueTypes, !valueTypes.isEmpty else {
            return unreadableText.counting(heldRows(), table: object.name, rewriteFor: rewrite)
        }
        let source = ValueTypeAddingSource(heldRows(), types: valueTypes)
        return unreadableText.counting(
            AsyncThrowingStream(unfolding: { try await source.next() }), table: object.name, rewriteFor: rewrite
        )
    }

    private func heldRows() -> AsyncThrowingStream<PluginStreamElement, Error> {
        let columns = self.columns
        let columnTypeNames = self.columnTypeNames
        let snapshot = self.rows
        if let unreadableColumn {
            return AsyncThrowingStream {
                $0.finish(throwing: OracleEngineError(.valueNotExported(column: unreadableColumn)))
            }
        }
        if !unloadedRows.isEmpty {
            guard let fillUnloaded else {
                return AsyncThrowingStream { $0.finish(throwing: UnloadedValueError.rowsNotFound) }
            }
            return Self.streamFilling(
                snapshot, unloadedRows: unloadedRows, fill: fillUnloaded,
                header: PluginStreamHeader(columns: columns, columnTypeNames: columnTypeNames, estimatedRowCount: snapshot.count)
            )
        }
        return AsyncThrowingStream { continuation in
            continuation.yield(.header(PluginStreamHeader(
                columns: columns,
                columnTypeNames: columnTypeNames,
                estimatedRowCount: snapshot.count
            )))
            if !snapshot.isEmpty {
                continuation.yield(.rows(snapshot))
            }
            continuation.finish()
        }
    }

    func streamExportRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        streamExportRows(table: object.name, databaseName: object.databaseName)
    }

    // Pulled rather than pumped by a task of its own, which kept every filled chunk the writer had not taken yet.
    func streamExportRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        let source = DocumentAligningSource(streamRows(table: table, databaseName: databaseName), documents: exportDocuments)
        return AsyncThrowingStream(unfolding: { try await source.next() })
    }

    // Pulled a chunk at a time, so a chunk is read only once the exporter has written the one before.
    private static func streamFilling(
        _ snapshot: [[PluginCellValue]],
        unloadedRows: [Int: UnloadedRow],
        fill: @escaping UnloadedValueFill,
        header: PluginStreamHeader
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let cursor = ExportChunkCursor()
        return AsyncThrowingStream(unfolding: {
            switch cursor.next(total: snapshot.count, chunkSize: filledChunkSize) {
            case nil:
                return nil
            case .header:
                return .header(header)
            case .rows(let range):
                return try await filledChunk(range, of: snapshot, unloadedRows: unloadedRows, fill: fill)
            }
        })
    }

    private static func filledChunk(
        _ range: Range<Int>,
        of snapshot: [[PluginCellValue]],
        unloadedRows: [Int: UnloadedRow],
        fill: UnloadedValueFill
    ) async throws -> PluginStreamElement {
        var chunk = Array(snapshot[range])
        let pending = range.compactMap { unloadedRows[$0] }
        guard !pending.isEmpty else { return .rows(chunk) }
        let filled = try await fill(pending)
        for index in range {
            guard let unloaded = unloadedRows[index] else { continue }
            for column in unloaded.columns.keys {
                guard let value = filled[unloaded.row.id]?[column] else { throw UnloadedValueError.rowsNotFound }
                chunk[index - range.lowerBound][column] = value
            }
        }
        return .rows(chunk)
    }

    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? {
        rows.count
    }

    func quoteIdentifier(_ identifier: String) -> String {
        quoteIdentifierFn(identifier)
    }

    func escapeStringLiteral(_ value: String) -> String {
        escapeStringFn(value)
    }

    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
        let generated = Set(generatedColumns.map { CatalogName($0) })
        return zip(columns, columnTypeNames).filter { generated.contains(CatalogName($0.0)) }.map {
            PluginColumnInfo(name: $0.0, dataType: $0.1, isGenerated: true)
        }
    }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        ""
    }

    // Held rows have no session to snapshot, so a format's BEGIN or COMMIT passes as a no-op.
    func execute(query: String) async throws -> PluginQueryResult {
        guard ExportSnapshotStatements.isTransactionStatement(query) else {
            throw ExportError.exportFailed("Execute is not supported for in-memory query result export")
        }
        return ExportSnapshotStatements.noResult
    }

    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo] {
        []
    }

    func fetchDependentTypes(table: String, databaseName: String) async throws -> [PluginEnumTypeInfo] {
        []
    }
}

/// Routes per-table export calls to each named result set's own `QueryResultExportDataSource`.
final class MultiQueryResultExportDataSource: PluginExportDataSource, @unchecked Sendable {
    private let dialectSource: QueryResultExportDataSource
    private let sourcesByName: [String: QueryResultExportDataSource]
    private let orderedSources: [QueryResultExportDataSource]

    var databaseTypeId: String { dialectSource.databaseTypeId }
    var lexicalFeatures: SQLLexicalFeatures { dialectSource.lexicalFeatures }

    init(namedSources: [(name: String, dataSource: QueryResultExportDataSource)]) throws {
        guard let first = namedSources.first else { throw ExportError.noTablesSelected }
        // All sets belong to one connection, including when only its dialect is still available.
        dialectSource = first.dataSource
        var map: [String: QueryResultExportDataSource] = [:]
        for entry in namedSources {
            map[entry.name] = entry.dataSource
        }
        self.sourcesByName = map
        self.orderedSources = namedSources.map(\.dataSource)
    }

    var unreadableTextWarnings: [String] {
        orderedSources.flatMap(\.unreadableTextWarnings)
    }

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let source = sourcesByName[table] else {
            return AsyncThrowingStream { $0.finish(throwing: ExportError.exportFailed("Unknown result set “\(table)”")) }
        }
        return source.streamRows(table: table, databaseName: databaseName)
    }

    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let source = sourcesByName[object.name] else {
            return AsyncThrowingStream {
                $0.finish(throwing: ExportError.exportFailed("Unknown result set “\(object.name)”"))
            }
        }
        return source.streamRows(for: object)
    }

    func streamExportRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        guard let source = sourcesByName[table] else {
            return AsyncThrowingStream { $0.finish(throwing: ExportError.exportFailed("Unknown result set “\(table)”")) }
        }
        return source.streamExportRows(table: table, databaseName: databaseName)
    }

    func streamExportRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        guard let source = sourcesByName[object.name] else {
            return AsyncThrowingStream {
                $0.finish(throwing: ExportError.exportFailed("Unknown result set “\(object.name)”"))
            }
        }
        return source.streamExportRows(for: object)
    }

    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? {
        try await sourcesByName[table]?.fetchApproximateRowCount(table: table, databaseName: databaseName)
    }

    func quoteIdentifier(_ identifier: String) -> String {
        dialectSource.quoteIdentifier(identifier)
    }

    func escapeStringLiteral(_ value: String) -> String {
        dialectSource.escapeStringLiteral(value)
    }

    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
        try await sourcesByName[table]?.fetchColumns(table: table, databaseName: databaseName) ?? []
    }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        ""
    }

    // Held rows have no session to snapshot, so a format's BEGIN or COMMIT passes as a no-op.
    func execute(query: String) async throws -> PluginQueryResult {
        guard ExportSnapshotStatements.isTransactionStatement(query) else {
            throw ExportError.exportFailed("Execute is not supported for in-memory query result export")
        }
        return ExportSnapshotStatements.noResult
    }

    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo] {
        []
    }

    func fetchDependentTypes(table: String, databaseName: String) async throws -> [PluginEnumTypeInfo] {
        []
    }
}

// Hands out the header first, then one row range per pull.
private final class ExportChunkCursor: @unchecked Sendable {
    enum Pull {
        case header
        case rows(Range<Int>)
    }

    private let lock = NSLock()
    private var sentHeader = false
    private var start = 0

    func next(total: Int, chunkSize: Int) -> Pull? {
        lock.withLock {
            guard sentHeader else {
                sentHeader = true
                return .header
            }
            guard start < total else { return nil }
            let range = start..<min(start + chunkSize, total)
            start = range.upperBound
            return .rows(range)
        }
    }
}

// Ends each row with the types of its values, a column for each column that has some.
// One consumer reads an export stream, so one call at a time reaches the iterator.
private final class ValueTypeAddingSource: @unchecked Sendable {
    private var iterator: AsyncThrowingStream<PluginStreamElement, Error>.AsyncIterator
    private let types: [[Int: String]]
    private let columns: [Int]
    private var offset = 0

    init(_ stream: AsyncThrowingStream<PluginStreamElement, Error>, types: [[Int: String]]) {
        iterator = stream.makeAsyncIterator()
        self.types = types
        columns = Set(types.lazy.flatMap(\.keys)).sorted()
    }

    func next() async throws -> PluginStreamElement? {
        guard let element = try await iterator.next() else { return nil }
        switch element {
        case .header(let header):
            let names = header.columnTypeNames
            var added = PluginStreamHeader(
                columns: header.columns + columns.indices.map { "tablepro_value_type_\($0 + 1)" },
                columnTypeNames: names + columns.map { names.indices.contains($0) ? names[$0] : "" },
                estimatedRowCount: header.estimatedRowCount
            )
            added.valueTypeColumns = Dictionary(
                uniqueKeysWithValues: columns.enumerated().map { ($1, header.columns.count + $0) }
            )
            return .header(added)
        case .rows(let rows):
            let start = offset
            offset += rows.count
            return .rows(rows.enumerated().map { index, row in
                row + columns.map { types[safe: start + index]?[$0].map(PluginCellValue.text) ?? .null }
            })
        }
    }
}

// One consumer reads an export stream, so one call at a time reaches the iterator.
private final class DocumentAligningSource: @unchecked Sendable {
    private var iterator: AsyncThrowingStream<PluginStreamElement, Error>.AsyncIterator
    private let documents: [RowExportDocument?]
    private var offset = 0

    init(_ stream: AsyncThrowingStream<PluginStreamElement, Error>, documents: [RowExportDocument?]) {
        iterator = stream.makeAsyncIterator()
        self.documents = documents
    }

    func next() async throws -> PluginExportStreamElement? {
        guard let element = try await iterator.next() else { return nil }
        switch element {
        case .header(let header):
            return .header(header)
        case .rows(let rows):
            let end = offset + rows.count
            let aligned = end <= documents.count ? Array(documents[offset..<end]) : []
            let complete = aligned.compactMap { $0?.document }
            offset = end
            return .rows(rows, documents: complete.count == rows.count ? complete : nil)
        }
    }
}
