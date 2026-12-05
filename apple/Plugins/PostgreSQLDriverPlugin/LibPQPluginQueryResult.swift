//
//  LibPQPluginQueryResult.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit

struct LibPQPluginQueryResult {
    let columns: [String]
    let columnOids: [UInt32]
    let columnTypeNames: [String]
    let rows: [[PluginCellValue]]
    let affectedRows: Int
    let commandTag: String?
    let isTruncated: Bool

    /// Send to first row, when the read went through single-row mode and could see one. The
    /// buffered `PQexec` path has no such boundary and leaves it nil.
    var firstRowTime: TimeInterval?

    var columnSources: [PostgreSQLColumnOrigins.Source?] = []
}

// What a sink-filled read returns: the shape and run of `LibPQPluginQueryResult` without its rows, which went into the
// column-batch sink (#4523). `columnTypeNames` is already geometry-adjusted and its unknown oids resolved, as
// `finishedRead` returns them.
struct LibPQSinkedReadOutcome {
    let columns: [String]
    let columnTypeNames: [String]
    let affectedRows: Int
    let isTruncated: Bool
    let firstRowTime: TimeInterval?
    let columnSources: [PostgreSQLColumnOrigins.Source?]
}
