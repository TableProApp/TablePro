//
//  ObjectCopyRowCopier.swift
//  TablePro
//
//  Moves one table's rows from the source driver to the target driver.
//
//  The write side holds one batch at a time: the stream hands back rows as they
//  arrive and each batch becomes one multi-row parameterized INSERT, so a table
//  of ten million rows costs the same to write as a table of ten. Values cross
//  as `PluginCellValue` rather than as SQL literals, which is what keeps a blob
//  a blob and a timestamp a timestamp.
//
//  The read side is only as incremental as the driver is. `streamRows` has a
//  protocol default that calls `execute` and yields the whole result at once, so
//  under a driver that inherits it a large table is materialised before the first
//  batch is written and Stop cannot land until it is. Export has the same
//  property through the same call; a capability that lets this refuse rather than
//  inherit would have to be declared by every plugin.
//
//  This is the write path CSV and JSON import already use, through the same
//  `SQLStatementGenerator` and its per-engine bind-parameter ceiling. The one
//  thing it adds is the schema, because the table being written is not the one
//  the target driver is pointed at.
//
//  A batch is bounded in bytes as well as in rows, through `SQLWriteBatchBudget`:
//  a bind-parameter count says nothing about size, and one statement is one packet
//  measured against the server's own `max_allowed_packet`.
//

import Foundation
import os
import TableProPluginKit

internal struct ObjectCopyRowCopier: Sendable {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ObjectCopyRowCopier")

    internal struct Outcome: Sendable {
        internal let inserted: Int
        internal let cancelled: Bool
        // The limit the source's stream stopped at, so the table holds only its leading rows.
        internal var rowCut: Int?
        internal var unreadableValues = 0
    }

    // Outside a transaction the batches a table wrote before failing stay in the target, and a count that left them out
    // would send a retry over them. So do the U+FFFD values in them.
    internal struct PartialFailure: LocalizedError {
        internal let written: Int
        internal let unreadableValues: Int
        internal let underlying: any Error

        internal var errorDescription: String? { underlying.localizedDescription }
    }

    internal let step: ObjectCopyTableStep
    internal let sourceDatabaseType: DatabaseType
    internal let targetDatabaseType: DatabaseType

    // `readContext` is Read-Only's, for a source whose connection runs at it: a view as the source runs its functions.
    // `identityInsert` is the target lease's own. Without one nobody would settle the setting, so it is never sent.
    internal func copy(
        from sourceDriver: any PluginDatabaseDriver,
        to targetDriver: any PluginDatabaseDriver,
        readContext: PluginStatementContext? = nil,
        identityInsert: IdentityInsertSession? = nil,
        afterBatch: (@Sendable () async throws -> Void)? = nil,
        onProgress: @Sendable (Int) -> Void
    ) async throws -> Outcome {
        let scopes = await openSessionScopes(source: sourceDriver, target: targetDriver)
        do {
            let outcome = try await allowingIdentityValues(in: identityInsert) {
                try await transfer(
                    from: sourceDriver, to: targetDriver, readContext: readContext, afterBatch: afterBatch,
                    onProgress: onProgress
                )
            }
            await scopes?.close()
            return outcome
        } catch {
            await scopes?.close()
            throw error
        }
    }

    // On the driver that writes the rows, so the streamed batches and the server-side INSERT both run under it.
    private func allowingIdentityValues(
        in session: IdentityInsertSession?,
        _ transfer: () async throws -> Outcome
    ) async throws -> Outcome {
        guard let session, let statements = step.identityInsert?.sessionStatements else { return try await transfer() }
        try await session.turnOn(statements)
        do {
            let outcome = try await transfer()
            await session.close()
            return outcome
        } catch {
            await session.close()
            throw error
        }
    }

    private func openSessionScopes(
        source: any PluginDatabaseDriver,
        target: any PluginDatabaseDriver
    ) async -> VerbatimTransferScopes? {
        guard VerbatimTransferScopes.isSameEngine(source: sourceDatabaseType, target: targetDatabaseType),
              !step.hasRowFilter else { return nil }
        guard step.serverSideInsert == nil else {
            return await VerbatimTransferScopes.open(writing: SessionScopeHandle(target))
        }
        return await VerbatimTransferScopes.open(
            reading: SessionScopeHandle(source), writing: SessionScopeHandle(target)
        )
    }

    private func transfer(
        from sourceDriver: any PluginDatabaseDriver,
        to targetDriver: any PluginDatabaseDriver,
        readContext: PluginStatementContext?,
        afterBatch: (@Sendable () async throws -> Void)?,
        onProgress: @Sendable (Int) -> Void
    ) async throws -> Outcome {
        if let statement = step.serverSideInsert {
            return try await copyOnServer(statement, using: targetDriver, onProgress: onProgress)
        }
        let generator = try makeGenerator(targetDriver: targetDriver)
        let budget = SQLWriteBatchBudget(columnCount: step.columns.count, generator: generator)
        var filler = SQLWriteBatchFiller<CopiedRow>(budget: budget)
        let cut = OSAllocatedUnfairLock<Int?>(initialState: nil)
        // The copy's SELECT states no engine ceiling, so only a limit the driver declares applies, as for its own export query.
        let rows = readContext.map { context in
            var context = context
            context.readFunctionCalls(in: step.sourceQuery, databaseType: sourceDatabaseType)
            return sourceDriver.streamRows(query: step.sourceQuery, context: context)
        } ?? sourceDriver.streamRows(query: step.sourceQuery)
        var stream = ExportRowCut<PluginStreamElement>.reporting(rows, engineCeiling: nil) { limit in
            cut.withLock { $0 = limit }
        }.makeAsyncIterator()

        let unreadableText = UnreadableTextTally(databaseType: sourceDatabaseType)
        var inserted = 0
        var unreadable = 0
        func outcome(cancelled: Bool, rowCut: Int? = nil) -> Outcome {
            Outcome(inserted: inserted, cancelled: cancelled, rowCut: rowCut, unreadableValues: unreadable)
        }
        func written(_ batch: [CopiedRow]) async throws {
            inserted += try await write(batch, generator: generator, driver: targetDriver, afterBatch: afterBatch)
            unreadable += unreadableText.count(in: batch.map(\.values))
            onProgress(inserted)
        }

        do {
            while let element = try await stream.next() {
                if Task.isCancelled { return outcome(cancelled: true) }
                guard case .rows(let rows) = element else { continue }
                for row in rows {
                    let copied = try aligned(row)
                    let rowBytes = budget.byteCount(of: copied.values)
                    guard let batch = filler.append(copied, bytes: rowBytes) else { continue }
                    try await written(batch)
                    if Task.isCancelled { return outcome(cancelled: true) }
                }
            }

            // A cancelled stream can end like a finished one, and writing the rows still pending would commit a stopped batch.
            if Task.isCancelled { return outcome(cancelled: true) }
            if let batch = filler.take() {
                try await written(batch)
            }
            return outcome(cancelled: Task.isCancelled, rowCut: cut.withLock { $0 })
        } catch is CancellationError {
            return outcome(cancelled: true)
        } catch where inserted > 0 {
            throw PartialFailure(written: inserted, unreadableValues: unreadable, underlying: error)
        }
    }

    // MARK: - Server side

    // One statement, run on the target driver, which for this path is also the source's.
    //
    // Cancellation is checked before it is sent and not after: a statement the server has already
    // been given runs to completion whatever the app does next, and reporting it as stopped would
    // leave the sheet claiming nothing was written over rows that were. The plan warns about that
    // before the user presses Copy.
    private func copyOnServer(
        _ statement: SyncStatement,
        using driver: any PluginDatabaseDriver,
        onProgress: @Sendable (Int) -> Void
    ) async throws -> Outcome {
        if Task.isCancelled { return Outcome(inserted: 0, cancelled: true) }
        let result = try await driver.execute(query: statement.sql)
        // The server's own count, never the plan's estimate. `rowsAffected` is not optional, so a
        // driver that reports nothing and a table that held nothing both come back as zero, and
        // standing the estimate in for that told the user a copy of an empty table had written
        // however many rows a stale table statistic guessed at. Under-reporting a count is a
        // worse-looking number; over-reporting one is a false claim about their data.
        let inserted = result.rowsAffected
        onProgress(inserted)
        return Outcome(inserted: inserted, cancelled: false)
    }

    // MARK: - Statements

    private struct CopiedRow {
        let values: [PluginCellValue]
        // By column index, for the columns `ObjectCopyTableStep.valueTypeColumns` names.
        let types: [Int: String]
    }

    private func makeGenerator(targetDriver: any PluginDatabaseDriver) throws -> SQLStatementGenerator {
        try SQLStatementGenerator(
            tableName: step.targetTable,
            schemaName: step.targetSchema,
            columns: step.columns,
            primaryKeyColumns: step.primaryKeyColumns,
            databaseType: targetDatabaseType,
            columnTypeNames: step.targetColumnTypeNames,
            parameterStyle: targetDriver.parameterStyle,
            insertOverridesSystemValue: step.identityInsert == .overridingSystemValue,
            quoteIdentifier: targetDriver.quoteIdentifier,
            typedLiteral: targetDriver.literal
        )
    }

    private func write(
        _ batch: [CopiedRow],
        generator: SQLStatementGenerator,
        driver: any PluginDatabaseDriver,
        afterBatch: (@Sendable () async throws -> Void)?
    ) async throws -> Int {
        guard !batch.isEmpty else { return 0 }
        guard let statement = generator.insertStatement(
            columns: step.columns, rows: batch.map(\.values), valueTypes: batch.map(\.types)
        ) else {
            throw ObjectCopyError.refused(String(
                format: String(localized: "Could not build an INSERT for %@."), step.qualifiedTargetName
            ))
        }
        // The generator's own parameter array rather than the batch flattened again, so the placeholder order is
        // decided in one place. `PluginCellValue` is text, bytes or null and `asAny` maps each to itself. The context
        // carries each value's target column type: Oracle wrote `00123` into a VARCHAR2 as 123 without it.
        _ = try await driver.executeParameterized(
            query: statement.sql,
            parameters: statement.parameters.map(PluginDriverAdapter.cellValue(for:)),
            context: statement.context
        )
        // Counted once it is kept: a batch whose commit fails is not.
        try await afterBatch?()
        return batch.count
    }

    // The SELECT names its columns, so a row that arrives with a different width means the source
    // answered a different question from the one the plan asked. Writing it would put values in
    // the wrong columns, so it stops the table instead.
    //
    // The width is checked before the coercion rather than after, because the coercion is
    // positional: a short row would have every value past the gap reshaped against the wrong
    // column's type.
    private func aligned(_ row: [PluginCellValue]) throws -> CopiedRow {
        let columnCount = step.columns.count
        guard row.count == columnCount + step.valueTypeColumns.count else {
            throw ObjectCopyError.refused(String.localizedStringWithFormat(
                String(localized: "%1$@ returned %2$lld values for %3$lld columns."),
                step.selection.qualifiedName, row.count, columnCount + step.valueTypeColumns.count
            ))
        }
        guard !step.valueTypeColumns.isEmpty else {
            return CopiedRow(values: step.coercer?.coerce(row) ?? row, types: [:])
        }
        var types: [Int: String] = [:]
        for (offset, column) in step.valueTypeColumns.enumerated() {
            types[column] = row[columnCount + offset].asText
        }
        let values = Array(row.prefix(columnCount))
        return CopiedRow(values: step.coercer?.coerce(values) ?? values, types: types)
    }
}
