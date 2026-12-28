//
//  RowImportBatchRun.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal struct RowImportRunItem: Sendable, Equatable {
    internal let url: URL
    internal let sourceName: String
    internal let formatId: String
    internal let targetTable: String
    internal let columnMapping: [String: String]
    internal let sourceFields: Set<String>
}

internal struct RowImportBatchPolicy: Sendable, Equatable {
    internal let errorHandling: ImportErrorHandling
    internal let wrapInTransaction: Bool

    internal init(errorHandling: ImportErrorHandling, wrapInTransaction: Bool) {
        self.errorHandling = errorHandling
        self.wrapInTransaction = wrapInTransaction
    }

    internal init(_ configuration: RowImportRunner.Configuration) {
        self.init(errorHandling: configuration.errorHandling, wrapInTransaction: configuration.wrapInTransaction)
    }

    internal var usesTransaction: Bool {
        wrapInTransaction && errorHandling != .skipAndContinue
    }
}

// The order the files run in, so a file's rows find the rows they point to already there.
internal struct RowImportFileOrder: Sendable {
    // Positions in the chosen files. The files stay in the order they were listed where no key links their tables.
    internal let files: [Int]
    // Made from `distinctTables(in:)`, so its members are tables and not files.
    internal let order: ForeignKeyWriteOrder
    // The members a file asks to empty.
    internal let emptied: Set<Int>
    private let runs: [[Int]]
    private let emptyingRuns: [[Int]]

    // `tables` holds each file's table, which two files can share.
    internal init(tables: [String], emptying: Set<Int>, order: ForeignKeyWriteOrder) {
        let filesByTable = Dictionary(grouping: tables.indices) { CatalogName(tables[$0]) }
        let filesOfMember = order.tables.map { filesByTable[CatalogName($0)] ?? [] }
        let linked = order.groups.contains { $0.members.count > 1 || !$0.selfReferencing.isEmpty }
        let files = linked ? order.groups.flatMap { $0.members.flatMap { filesOfMember[$0] } } : Array(tables.indices)
        let runOfFile = Dictionary(uniqueKeysWithValues: files.enumerated().map { ($1, $0) })
        self.files = files
        self.order = order
        runs = filesOfMember.map { $0.compactMap { runOfFile[$0] } }
        emptyingRuns = filesOfMember.map { $0.filter(emptying.contains).compactMap { runOfFile[$0] } }
        emptied = Set(order.tables.indices.filter { filesOfMember[$0].contains(where: emptying.contains) })
    }

    // Where a table's files are in the run.
    internal func runs(of member: Int) -> [Int] { runs[member] }
    internal func emptyingRuns(of member: Int) -> [Int] { emptyingRuns[member] }

    // Emptied before any row goes in, children first. A table no key links is left to its own file, so a file that
    // cannot run leaves it as it was.
    internal var linkedGroupsToEmpty: [ForeignKeyWriteOrder.Group] {
        order.groups.filter { $0.members.count > 1 && !emptied.isDisjoint(with: $0.members) }
    }

    internal static func distinctTables(in tables: [String]) -> [String] {
        var seen: Set<CatalogName> = []
        return tables.filter { seen.insert(CatalogName($0)).inserted }
    }
}

internal struct RowImportBatchReport: Sendable {
    internal enum FileOutcome: Sendable {
        case imported(PluginImportResult)
        case failed(any Error, rowsBefore: Int)
        case stopped(rowsBefore: Int)
        case notRun
    }

    internal enum Ending: Equatable, Sendable {
        case completed
        case failed(file: Int)
        case stopped(file: Int)
    }

    internal let files: [RowImportRunItem]
    internal let outcomes: [FileOutcome]
    internal let ending: Ending
    internal let transaction: ImportTransactionOutcome
    internal let executionTime: TimeInterval
    internal var stopResult: ImportStopResult?
    // Rolled back under Stop and Commit, since the commit would have left these tables empty.
    internal var tablesSpared: [String] = []
    // Emptied for files that never filled them, with no transaction to bring the rows back.
    internal var tablesLeftEmpty: [String] = []

    internal var rowsKept: Bool {
        switch transaction {
        case .rolledBack, .endedByServer, .unconfirmed:
            return false
        case .untracked, .committed, .committedBeforeRollback, .endedByFile:
            return true
        }
    }

    internal var importedRowCount: Int {
        outcomes.reduce(0) { total, outcome in
            guard case .imported(let result) = outcome else { return total }
            return total + result.executedStatements
        }
    }

    internal var failure: (any Error)? {
        guard case .failed(let index) = ending, case .failed(let error, _) = outcomes[index] else { return nil }
        return error
    }

    internal var hasFailures: Bool {
        outcomes.contains { outcome in
            if case .imported(let result) = outcome { return result.skippedStatements > 0 }
            if case .failed = outcome { return true }
            return false
        }
    }
}
