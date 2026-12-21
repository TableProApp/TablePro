//
//  DatabaseDriver+Batches.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension DatabaseDriver {
    func executeBatch(
        query: String,
        rowCap: Int?,
        parameters: [Any?]?,
        context: PluginStatementContext
    ) async throws -> QueryBatchResult? {
        try await executeBatch(query: query, rowCap: rowCap, parameters: parameters)
    }

    /// `query` sent as one batch and read to its end.
    ///
    /// A driver that declared batches and then declines one gets the text as a single statement, which is what it
    /// was sent as before batches existed.
    func answerBatch(
        query: String,
        rowCap: Int?,
        parameters: [Any?]?,
        context: PluginStatementContext? = nil
    ) async throws -> QueryBatchResult {
        let batch: QueryBatchResult?
        if let context {
            batch = try await executeBatch(query: query, rowCap: rowCap, parameters: parameters, context: context)
        } else {
            batch = try await executeBatch(query: query, rowCap: rowCap, parameters: parameters)
        }
        if let batch { return batch }
        let single: QueryResult
        if let context {
            single = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters, context: context)
        } else {
            single = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        }
        return QueryBatchResult(
            resultSets: single.columns.isEmpty ? [] : [single],
            rowsAffected: single.columns.isEmpty ? single.rowsAffected : 0,
            errors: [],
            discardedResultSetCount: 0,
            executionTime: single.executionTime
        )
    }
}
