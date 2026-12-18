//
//  DatabaseAccessBridge+Projection.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension DatabaseAccessBridge {
    // The columns an answer keeps, in order. A driver that writes its own SELECT, as Oracle's and SQL Server's do, can
    // read every column of the table.
    struct ResultProjection: Equatable, Sendable {
        let columns: [String]
        // A document store's columns come from sampled documents, so a field no document of the page holds is left out.
        let allowsAbsent: Bool
    }

    // Names match by code points, as the server tells them apart. A column the server left out, such as an Oracle
    // INVISIBLE one, fails the read rather than answer without it.
    static func project(_ result: QueryResult, onto projection: ResultProjection) throws -> QueryResult {
        let names = result.columns.map { Array($0.unicodeScalars) }
        var kept: [Int] = []
        var missing: [String] = []
        for column in projection.columns {
            if let index = names.firstIndex(of: Array(column.unicodeScalars)) {
                kept.append(index)
            } else {
                missing.append(column)
            }
        }
        guard missing.isEmpty || projection.allowsAbsent else {
            throw DatabaseAccessError.dataSourceError(
                String(format: String(localized: "The server did not return column(s): %@"), missing.joined(separator: ", "))
            )
        }
        guard kept != Array(result.columns.indices) else { return result }
        let position = Dictionary(kept.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
        func picked<Element>(_ values: [Element]) -> [Element]? {
            values.count == result.columns.count ? kept.map { values[$0] } : nil
        }
        var projected = QueryResult(
            columns: kept.map { result.columns[$0] },
            columnTypes: picked(result.columnTypes) ?? [],
            rows: result.rows.map { row in kept.map { $0 < row.count ? row[$0] : .null } },
            rowsAffected: result.rowsAffected,
            executionTime: result.executionTime,
            error: result.error
        )
        projected.timing = result.timing
        projected.isTruncated = result.isTruncated
        projected.statusMessage = result.statusMessage
        projected.columnMeta = result.columnMeta.flatMap(picked)
        projected.columnOrigins = result.columnOrigins.flatMap(picked)
        projected.rowLocators = result.rowLocators
        projected.serverOutput = result.serverOutput
        projected.exportDocuments = result.exportDocuments
        projected.absentCells = result.absentCells.mapValues { Set($0.compactMap { position[$0] }) }.filter { !$0.value.isEmpty }
        projected.unloadedCells = result.unloadedCells.mapValues { cells in
            Dictionary(cells.compactMap { column, length in position[column].map { ($0, length) } }, uniquingKeysWith: { first, _ in first })
        }.filter { !$0.value.isEmpty }
        return projected
    }
}
