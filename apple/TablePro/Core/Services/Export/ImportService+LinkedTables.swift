//
//  ImportService+LinkedTables.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Files next to each other in the run whose rows no order fits, with the keys to count once they are in.
internal struct RelaxedUnit: Equatable, Sendable {
    internal let runs: ClosedRange<Int>
    internal let checks: [ForeignKeyCheck]
}

// A one-file import into a table that points at itself, so the app opens the transaction and the file joins it.
@MainActor
internal struct SelfReferencingImport {
    internal let policy: RowImportBatchPolicy
    internal let order: RowImportFileOrder

    // Nil where the table does not point at itself or the server holds no keys.
    internal static func read(
        table: String,
        schema: String?,
        database: String?,
        emptying: Bool,
        policy: RowImportBatchPolicy,
        driver: DatabaseDriver
    ) async -> SelfReferencingImport? {
        let order = await ForeignKeyWriteOrder.read(tables: [table], schema: schema, database: database, on: driver)
        guard order.groups.contains(where: { !$0.selfReferencing.isEmpty }),
              await ForeignKeyEnforcement.isOn(driver) else { return nil }
        return SelfReferencingImport(
            policy: policy, order: RowImportFileOrder(tables: [table], emptying: emptying ? [0] : [], order: order)
        )
    }
}

internal extension ImportService {
    // Linked tables, and a table that points at itself where its own file could not empty or fill it with the checks
    // on. A key is cleared only in the import's own transaction, which can put it back.
    func emptyingsInTransaction(
        _ order: RowImportFileOrder,
        policy: RowImportBatchPolicy,
        driver: DatabaseDriver,
        schema: String?,
        owner: ImportDataSinkAdapter
    ) async throws -> [ForeignKeyWriteOrder.Emptying] {
        let owns = run.snapshot.holder == .owned
        let relaxes = owns && policy.errorHandling == .stopAndRollback
        let groups = order.order.groups.filter {
            !order.emptied.isDisjoint(with: $0.members) && ($0.members.count > 1 || (owns && !$0.selfReferencing.isEmpty))
        }
        guard !groups.isEmpty else { return [] }
        return try await owner.withImportRead {
            var steps: [ForeignKeyWriteOrder.Emptying] = []
            for group in groups {
                let step = owns
                    ? await order.order.emptying(group, only: order.emptied, schema: schema, on: driver)
                    : order.order.emptying(group, only: order.emptied, databaseType: driver.connection.type)
                if group.members.count > 1 || relaxes || !step.unlinks.isEmpty { steps.append(step) }
            }
            return steps
        }
    }

    // Under Stop and Commit the checks stay on: what is kept after a failure can miss rows the others point at.
    func relaxedUnits(
        of order: RowImportFileOrder,
        policy: RowImportBatchPolicy,
        driver: DatabaseDriver,
        schema: String?,
        owner: ImportDataSinkAdapter
    ) async throws -> [RelaxedUnit] {
        guard run.snapshot.holder == .owned, policy.errorHandling == .stopAndRollback else { return [] }
        // SQLite would keep putting its checks off in the transaction Manual Commit hands to the user.
        guard owner.commitsAtEnd || SQLTypeFamily.of(driver.connection.type) != .sqlite else { return [] }
        let units = order.order.units(emptyingFirst: false).filter(\.needsRelaxedKeys)
        guard !units.isEmpty, try await owner.withImportRead({ await ForeignKeyEnforcement.isOn(driver) }) else { return [] }
        var relaxed: [RelaxedUnit] = []
        for unit in units {
            let runs = unit.members.flatMap(order.runs(of:))
            let checks = try await owner.withImportRead {
                await order.order.keyChecks(for: unit.members, schema: schema, on: driver)
            }
            guard !checks.isEmpty, let first = runs.min(), let last = runs.max() else { continue }
            relaxed.append(RelaxedUnit(runs: first...last, checks: checks))
        }
        return relaxed
    }

    func relaxKeys(
        _ checks: [ForeignKeyCheck], on driver: DatabaseDriver, through owner: ImportDataSinkAdapter
    ) async throws -> RelaxedForeignKeys? {
        let control = run
        let opened = try await owner.withImportRead {
            try await RelaxedForeignKeys.open(checks, on: driver, isStopped: { control.stopChoice != nil })
        }
        guard let opened else { return nil }
        owner.checkBeforeCommit { try await opened.settle() }
        return opened
    }

    func settleKeys(_ relaxed: RelaxedForeignKeys?, through owner: ImportDataSinkAdapter) async throws {
        guard let relaxed else { return }
        let control = run
        try await owner.withImportRead {
            try await relaxed.settle { if control.stopChoice != nil { throw PluginImportCancellationError() } }
        }
    }

    // `currentIndex` follows the table being emptied, which is the file a failure names.
    func empty(
        _ steps: [ForeignKeyWriteOrder.Emptying],
        of files: [RowImportRunItem],
        in order: RowImportFileOrder,
        driver: DatabaseDriver,
        schema: String?,
        owner: ImportDataSinkAdapter,
        checked stamps: [ImportFileStamp] = [],
        currentIndex: inout Int
    ) async throws {
        var sinks: [Int: ImportDataSinkAdapter] = [:]
        let heldTransaction = run.snapshot.currentState.holdsTransaction
        for index in steps.flatMap(\.deletes).flatMap(order.emptyingRuns(of:)) {
            currentIndex = index
            let sink = emptyingSink(for: files[index], index: index, driver: driver, schema: schema)
            try await sink.prepareImportRun()
            // Every table's columns before the first delete, so a read that fails leaves all of them as they were.
            try await sink.prepareRowWrites()
            sinks[index] = sink
        }
        // A driver can answer the columns after one of its reads ended the transaction.
        if heldTransaction, run.snapshot.currentState == .idle { throw ImportTransactionLostError() }
        var unverified = stamps
        for step in steps {
            if !step.unlinks.isEmpty { run.record { $0.clearsKeys = true } }
            for unlink in step.unlinks {
                guard let index = order.emptyingRuns(of: unlink.member).first else { continue }
                currentIndex = index
                try await owner.importCheckpoint()
                try await sinks[index]?.clearColumnsInTargetTable(unlink.columns)
            }
            for index in step.deletes.flatMap(order.emptyingRuns(of:)) {
                currentIndex = index
                try await owner.importCheckpoint()
                // The rows of a checked file are read a second time to go in, and a Stop can have waited here for long.
                for (file, stamp) in unverified.enumerated() where ImportFileStamp(of: files[file].url) != stamp {
                    currentIndex = file
                    throw ImportEmptyingRefusal.unreadableFile(
                        name: files[file].sourceName,
                        reason: String(localized: "The file changed while it was being checked."))
                }
                unverified = []
                state.fileIndex = index
                state.fileName = files[index].sourceName
                // Before the delete, so a Stop asked while it runs already knows the table waits for its file.
                run.record { $0.effects[index]?.emptiedAhead = true }
                try await sinks[index]?.deleteAllRowsFromTargetTable()
            }
            if !step.unlinks.isEmpty { run.record { $0.clearsKeys = false } }
        }
    }

    // The transaction is open. Nil where the checks stay on.
    func prepare(
        _ selfReferencing: SelfReferencingImport,
        item: RowImportRunItem,
        driver: DatabaseDriver,
        schema: String?,
        owner: ImportDataSinkAdapter
    ) async throws -> RelaxedForeignKeys? {
        let order = selfReferencing.order
        let steps = try await emptyingsInTransaction(
            order, policy: selfReferencing.policy, driver: driver, schema: schema, owner: owner)
        var index = 0
        try await empty(
            steps, of: [item], in: order, driver: driver, schema: schema, owner: owner, currentIndex: &index)
        let units = try await relaxedUnits(
            of: order, policy: selfReferencing.policy, driver: driver, schema: schema, owner: owner)
        guard let unit = units.first else { return nil }
        return try await relaxKeys(unit.checks, on: driver, through: owner)
    }
}
