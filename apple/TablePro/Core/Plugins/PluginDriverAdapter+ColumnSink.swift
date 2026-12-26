import Foundation
import TableProPluginKit

extension PluginDriverAdapter {
    var providesColumnBatchSink: Bool { pluginDriver.providesColumnBatchSink }

    // Parameters are made Sendable here, on the caller's actor, before the driver call leaves it, as the row path does.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [Any?]?,
        context: PluginStatementContext,
        into sink: StoredResultSink
    ) async throws -> QueryResult {
        try await executeUserQuery(
            query: query,
            rowCap: rowCap,
            cellValues: parameters?.map(Self.cellValue(for:)),
            parameterKinds: TypedParameterValue.kinds(of: parameters),
            context: context,
            into: sink
        )
    }

    @concurrent
    private func executeUserQuery(
        query: String,
        rowCap: Int?,
        cellValues: [PluginCellValue]?,
        parameterKinds: [PluginColumnKind?]?,
        context: PluginStatementContext,
        into sink: StoredResultSink
    ) async throws -> QueryResult {
        try admit(query)
        try refuseUnenforcedPolicy(context)
        let described = statementContext(query, approvedAs: context, parameterKinds: parameterKinds).asUserStatement
        try Task.checkCancellation()
        let sinked = try await pluginDriver.executeUserQuery(
            query: query, rowCap: rowCap, parameters: cellValues, context: described, into: sink
        )
        return mapSinkedResult(sinked)
    }

    // The rows already went into the store, so this carries none. Mirrors `mapQueryResult` for the fields it shares.
    func mapSinkedResult(_ sinked: PluginSinkedResult) -> QueryResult {
        let columnTypes = mapColumnTypes(
            rawTypeNames: sinked.columnTypeNames,
            classificationHints: PluginResultColumnHints.hints(from: sinked.columnMeta, columnCount: sinked.columns.count)
        )
        var result = QueryResult(
            columns: sinked.columns,
            columnTypes: columnTypes,
            rows: [],
            rowsAffected: sinked.rowsAffected,
            executionTime: sinked.timing.total,
            error: nil
        )
        result.isTruncated = sinked.isTruncated
        result.statusMessage = sinked.statusMessage
        result.timing = sinked.timing
        result.columnMeta = sinked.columnMeta?.map {
            ResultColumnMeta(isPrimaryKey: $0.isPrimaryKey, isNullable: $0.isNullable, isAutoIncrement: $0.isIdentity)
        }
        result.columnOrigins = sinked.columnOrigins
        result.valueTypes = sinked.valueTypes ?? [:]
        return result
    }
}
