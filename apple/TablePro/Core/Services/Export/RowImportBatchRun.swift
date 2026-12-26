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
internal struct RowImportFileOrder: Equatable, Sendable {
    // Positions in the chosen files. The files stay in the order they were listed where no key links their tables.
    internal let files: [Int]
    // The files whose tables have to be emptied before any row goes in, children first. A table no key links is left
    // to its own file, so a file that cannot run leaves it as it was.
    internal let emptiedFirst: [Int]

    internal init(files: [Int], emptiedFirst: [Int] = []) {
        self.files = files
        self.emptiedFirst = emptiedFirst
    }

    // `tables` holds each file's table, which two files can share, and `order` is made from `distinctTables(in:)`.
    internal init(tables: [String], emptying: Set<Int>, order: ForeignKeyWriteOrder) {
        guard order.groups.contains(where: { $0.members.count > 1 }) else {
            self.init(files: Array(tables.indices))
            return
        }
        let filesByTable = Dictionary(grouping: tables.indices) { CatalogName(tables[$0]) }
        let distinct = Self.distinctTables(in: tables)
        func files(of member: Int) -> [Int] { filesByTable[CatalogName(distinct[member])] ?? [] }
        self.init(
            files: order.groups.flatMap { $0.members.flatMap(files(of:)) },
            emptiedFirst: order.groups.filter { $0.members.count > 1 }.flatMap { group in
                group.members.reversed().flatMap(files(of:)).filter(emptying.contains)
            }
        )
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
