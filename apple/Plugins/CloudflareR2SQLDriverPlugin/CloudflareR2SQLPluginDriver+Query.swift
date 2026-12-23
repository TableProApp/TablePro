//
//  CloudflareR2SQLPluginDriver+Query.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProR2SQLCore

extension CloudflareR2SQLPluginDriver {
    func execute(query: String) async throws -> PluginQueryResult {
        let started = Date()
        return Self.queryResult(R2SQLRowMapper.map(try await run(sql: query)), started: started)
    }

    // Under a byte limit the reply is read only until its rows cross it.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await PluginParameterBinder.withHostContext(context) {
            guard let byteLimit = context.resultByteLimit else {
                return try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
            }
            let started = Date()
            let sql = try boundSQL(query, parameters: parameters ?? [], context: context)
            let read = try await run(sql: sql, limit: R2SQLReadLimit.reply(rowCap: rowCap, byteLimit: byteLimit))
            let result = Self.queryResult(R2SQLRowMapper.map(read.result), started: started, isTruncated: read.isCut)
            return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
        }
    }

    // As `executeParameterized` writes them: R2 SQL takes no parameters, and its strings no backslash escapes.
    private func boundSQL(
        _ query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) throws -> String {
        guard !parameters.isEmpty else { return query }
        let kinds = context.parameterKinds
        return try PluginParameterBinder.bind(
            query,
            literals: parameters.enumerated().map { index, value in
                sqlLiteral(for: value, kind: kinds.flatMap { $0.indices.contains(index) ? $0[index] : nil })
            },
            style: parameterStyle,
            features: context.lexicalFeatures ?? []
        )
    }

    private static func queryResult(
        _ mapped: R2SQLResultSet,
        started: Date,
        isTruncated: Bool = false
    ) -> PluginQueryResult {
        PluginQueryResult(
            columns: mapped.columns,
            columnTypeNames: mapped.columnTypeNames,
            rows: mapped.rows.map { $0.map(Self.cellValue) },
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(started),
            isTruncated: isTruncated,
            statusMessage: Self.ceilingMessage(rowCount: mapped.rows.count)
        )
    }

    /// A result as long as the engine's ceiling cannot say whether more rows exist, so it says
    /// where it stopped instead of passing for the whole answer.
    static func ceilingMessage(rowCount: Int) -> String? {
        guard rowCount >= CloudflareR2SQLMetadata.maximumRows else { return nil }
        return String(
            format: String(localized: "Stopped at %lld rows, the most R2 SQL returns from one query."),
            CloudflareR2SQLMetadata.maximumRows
        )
    }

    private static func cellValue(_ value: R2SQLValue) -> PluginCellValue {
        switch value {
        case .null:
            return .null
        case .text(let text):
            return .text(text)
        case .bytes(let bytes):
            return .bytes(Data(bytes))
        }
    }
}
