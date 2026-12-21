//
//  PluginDriverAdapter+Batches.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension PluginDriverAdapter {
    func executeBatch(
        query: String,
        rowCap: Int?,
        parameters: [Any?]?,
        context: PluginStatementContext
    ) async throws -> QueryBatchResult? {
        try await executeBatch(
            query: query,
            rowCap: rowCap,
            cellValues: parameters?.map(Self.cellValue(for:)),
            parameterKinds: TypedParameterValue.kinds(of: parameters),
            context: context
        )
    }

    @concurrent
    private func executeBatch(
        query: String,
        rowCap: Int?,
        cellValues: [PluginCellValue]?,
        parameterKinds: [PluginColumnKind?]?,
        context: PluginStatementContext
    ) async throws -> QueryBatchResult? {
        try admit(query)
        try refuseUnenforcedPolicy(context)
        let described = statementContext(query, approvedAs: context, parameterKinds: parameterKinds).asUserStatement
        try Task.checkCancellation()
        return try await pluginDriver.executeBatch(
            query: query, rowCap: rowCap, parameters: cellValues, context: described
        ).map(mapBatchResult)
    }

    func mapBatchResult(_ batch: PluginBatchResult) -> QueryBatchResult {
        QueryBatchResult(
            resultSets: batch.resultSets.map(mapQueryResult),
            rowsAffected: batch.rowsAffected,
            errors: batch.errors,
            discardedResultSetCount: batch.discardedResultSetCount,
            executionTime: batch.executionTime
        )
    }
}
