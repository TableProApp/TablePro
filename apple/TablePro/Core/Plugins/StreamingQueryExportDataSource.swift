//
//  StreamingQueryExportDataSource.swift
//  TablePro
//
//  Streaming export data source for query results.
//  Re-executes the query and streams rows directly from the database to the export plugin,
//  bypassing in-memory storage. Allows exporting large result sets without loading all rows into memory.
//

import Foundation
import os
import TableProPluginKit

final class StreamingQueryExportDataSource: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId: String
    let lexicalFeatures: SQLLexicalFeatures

    private let query: String
    private let driver: DatabaseDriver
    private let dbType: DatabaseType
    private let safeModeIsReadOnly: Bool
    private let rowCut = OSAllocatedUnfairLock<Int?>(initialState: nil)
    private let unreadableText: UnreadableTextTally
    // The rules a masking layer applies to these rows after they leave here.
    private let maskingPolicy: MaskingPolicy
    private let sourceTableName: String?
    private let generatedColumns: Set<String>

    private static let logger = Logger(subsystem: "com.TablePro", category: "StreamingQueryExport")

    // Where the driver stopped the stream at a limit it declared, so the file is partial.
    var driverRowCut: Int? {
        rowCut.withLock { $0 }
    }

    // A result has no table to name, so the warning counts the whole run.
    var unreadableTextWarnings: [String] {
        unreadableText.warnings(namingTables: false)
    }

    init(
        query: String,
        driver: DatabaseDriver,
        databaseType: DatabaseType,
        safeModeIsReadOnly: Bool = false,
        maskingPolicy: MaskingPolicy = .none,
        sourceTableName: String? = nil,
        generatedColumns: Set<String> = []
    ) {
        self.query = query
        self.maskingPolicy = maskingPolicy
        self.sourceTableName = sourceTableName
        self.generatedColumns = generatedColumns
        self.unreadableText = UnreadableTextTally(databaseType: databaseType)
        self.safeModeIsReadOnly = safeModeIsReadOnly
        self.driver = driver
        self.dbType = databaseType
        self.databaseTypeId = databaseType.rawValue
        self.lexicalFeatures = SQLLexicalResolver.executionFeatures(for: databaseType, session: driver.sessionLexicalState)
    }

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        rows(table: table, addsValueTypeColumns: false)
    }

    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
        rows(table: object.name, addsValueTypeColumns: object.readsValueTypes)
    }

    private func rows(table: String, addsValueTypeColumns: Bool) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let rowCut = rowCut
        let rows = driver.streamRows(
            query: query, safeModeIsReadOnly: safeModeIsReadOnly, addsValueTypeColumns: addsValueTypeColumns,
            isTyped: true
        )
        let cut = ExportRowCut<PluginStreamElement>.reporting(rows, engineCeiling: nil) { limit in
            rowCut.withLock { $0 = limit }
        }
        return unreadableText.counting(cut, table: table, rewriteFor: UnreadableTextTally.masked(by: maskingPolicy, table: sourceTableName))
    }

    func streamExportRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        streamExportRows(table: object.name, databaseName: object.databaseName)
    }

    func streamExportRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        let rowCut = rowCut
        let rows = driver.streamExportRows(query: query, safeModeIsReadOnly: safeModeIsReadOnly, isTyped: true)
        let cut = ExportRowCut<PluginExportStreamElement>.reporting(rows, engineCeiling: nil) { limit in
            rowCut.withLock { $0 = limit }
        }
        return unreadableText.counting(cut, table: table, rewriteFor: UnreadableTextTally.masked(by: maskingPolicy, table: sourceTableName))
    }

    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? {
        nil
    }

    func quoteIdentifier(_ identifier: String) -> String {
        driver.quoteIdentifier(identifier)
    }

    func escapeStringLiteral(_ value: String) -> String {
        driver.escapeStringLiteral(value)
    }

    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
        generatedColumns.sorted().map {
            PluginColumnInfo(name: $0, dataType: "", isGenerated: true)
        }
    }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        ""
    }

    func execute(query: String) async throws -> PluginQueryResult {
        guard !ExportSnapshotStatements.isTransactionStatement(query) else {
            return ExportSnapshotStatements.noResult
        }
        let result = try await driver.execute(query: query)
        var mapped = PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypes.map { $0.rawType ?? "" },
            rows: result.rows,
            rowsAffected: result.rowsAffected,
            executionTime: result.executionTime
        )
        mapped.exportDocuments = result.exportDocuments
        mapped.absentCells = result.absentCells
        return mapped
    }

    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo] {
        []
    }

    func fetchDependentTypes(table: String, databaseName: String) async throws -> [PluginEnumTypeInfo] {
        []
    }
}
