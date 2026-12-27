import Foundation
import os
import TableProFFI
import TableProPluginKit

// A reader that can take the core's rows as they are, instead of one cell at a time.
nonisolated protocol EngineResultAdopting: AnyObject {
    func adopt(_ set: TableProFFI.ResultSet)
}

nonisolated extension OracleEngineDriver {
    struct FinishedRun {
        let report: OracleRunReport
        let set: TableProFFI.ResultSet?
        let timing: PluginQueryTiming

        var columns: [String] { self.set?.columns().map(\.name) ?? [] }
        var columnTypeNames: [String] { self.set?.columns().map(\.typeName) ?? [] }

        func result() throws -> PluginQueryResult {
            PluginQueryResult(
                columns: columns,
                columnTypeNames: columnTypeNames,
                rows: try set.map { try $0.pluginRows(0..<$0.rowCount()) } ?? [],
                rowsAffected: report.rowsAffected,
                timing: timing,
                isTruncated: report.isTruncated,
                columnMeta: OracleColumnClass.resultMeta(columns: columns, typeNames: columnTypeNames)
            )
        }

        var shape: PluginSinkedResult {
            PluginSinkedResult(
                columns: columns,
                columnTypeNames: columnTypeNames,
                rowsAffected: report.rowsAffected,
                timing: timing,
                isTruncated: report.isTruncated,
                columnMeta: OracleColumnClass.resultMeta(columns: columns, typeNames: columnTypeNames)
            )
        }
    }

    // MARK: - Running

    func follow(
        _ sql: String,
        parameters: [EngineParameter] = [],
        limits: OracleRunLimits = OracleRunLimits()
    ) async throws -> FinishedRun {
        let engine = try openEngine()
        return try await follow(sql) {
            engine.run(sql: sql, parameters: parameters, settings: limits.settings, listener: $0)
        }
    }

    func follow(
        _ sql: String,
        onProgress: (QueryRun, [RunEvent]) async -> Void = { _, _ in },
        start: (RunListener) -> QueryRun
    ) async throws -> FinishedRun {
        try Task.checkCancellation()
        let heldTransaction = state.withLockUnchecked { $0.holdsTransaction }
        let clock = ContinuousClock()
        let started = clock.now
        var firstRow: TimeInterval?
        let follower = OracleRunFollower()
        let run = start(follower)
        let report = await stoppable(by: { run.cancel() }) {
            await follower.follow(run) { events in
                if firstRow == nil, events.contains(where: \.bringsRows) {
                    firstRow = (clock.now - started).seconds
                }
                await onProgress(run, events)
            }
        }
        settle(report, heldTransaction: heldTransaction)
        try report.check(sql: sql, heldTransaction: heldTransaction)
        return FinishedRun(
            report: report,
            set: run.resultSet(index: 0),
            timing: PluginQueryTiming(total: (clock.now - started).seconds, firstRow: firstRow)
        )
    }

    private func settle(_ report: OracleRunReport, heldTransaction: Bool) {
        state.withLockUnchecked { state in
            switch report.transaction {
            case .idle: state.holdsTransaction = false
            case .inTransaction, .failed: state.holdsTransaction = true
            case .unknown: state.holdsTransaction = heldTransaction
            }
            #if !os(iOS)
            // iOS never reads the output back.
            state.output.append(report)
            #endif
        }
    }

    // MARK: - Execute

    func execute(query: String) async throws -> PluginQueryResult {
        try await execute(query: query, context: PluginStatementContext())
    }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        if let answer = try await healthCheck(query) { return answer }
        guard context.isHostCleanup else { return try await follow(query).result() }
        // Cleanup reaches the server whatever a Stop did to this task.
        return try await Task { try await self.follow(query).result() }.value
    }

    // The host's health check is `SELECT 1`, which a server before 23ai refuses.
    private func healthCheck(_ query: String) async throws -> PluginQueryResult? {
        guard query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "select 1",
              serverRelease?.selectsWithoutFrom != true else { return nil }
        let started = ContinuousClock.now
        try await ping()
        return PluginQueryResult(
            columns: ["1"],
            columnTypeNames: ["NUMBER"],
            rows: [[.text("1")]],
            rowsAffected: 0,
            executionTime: (ContinuousClock.now - started).seconds
        )
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await executeParameterized(query: query, parameters: parameters, context: PluginStatementContext())
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        guard !parameters.isEmpty else { return try await execute(query: query, context: context) }
        return try await follow(
            query, parameters: OracleEngineParameters.parameters(parameters, context: context)
        ).result()
    }

    func executeUserQuery(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginQueryResult {
        try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters, context: PluginStatementContext())
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await userRun(query: query, rowCap: rowCap, parameters: parameters, context: context).result()
    }

    var providesColumnBatchSink: Bool { true }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext,
        into sink: any PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let finished = try await userRun(query: query, rowCap: rowCap, parameters: parameters, context: context)
        guard let adopter = sink as? any EngineResultAdopting else {
            let result = try finished.result()
            sink.append(result: result)
            return finished.shape
        }
        if let set = finished.set { adopter.adopt(set) }
        return finished.shape
    }

    // The core stops a query at the cap and runs every other statement to its end.
    private func userRun(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> FinishedRun {
        try await follow(
            query,
            parameters: OracleEngineParameters.parameters(parameters ?? [], context: context),
            limits: .capped(rowCap, bytes: context.resultByteLimit)
        )
    }

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        try await follow(query, limits: .capped(max(rowCap, 1))).result()
    }

    func fetchServerOutput() async throws -> PluginServerOutput {
        state.withLockUnchecked { $0.output.drain() }
    }

    // MARK: - Streaming

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        rowStream(query: query, rowsPerBatch: 1_000, rowBudget: nil)
    }

    // Each row on its own, for the iOS grid, which cuts every value for display as it arrives.
    func streamEachRow(query: String, rowBudget: Int?) -> AsyncThrowingStream<PluginStreamElement, Error> {
        rowStream(query: query, rowsPerBatch: 1, rowBudget: rowBudget)
    }

    private func rowStream(
        query: String,
        rowsPerBatch: UInt64,
        rowBudget: Int?
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        var limits = OracleRunLimits(rows: OracleRunLimits.unboundedRows)
        if let rowBudget { limits = .capped(rowBudget) }
        return PluginRowStream.makeBounded { [limits] continuation, abort in
            let reading = Task {
                do {
                    let engine = try self.openEngine()
                    var delivery = OracleRowDelivery(rowsPerBatch: rowsPerBatch, continuation: continuation)
                    var failure: (any Error)?
                    _ = try await self.follow(query) { run, events in
                        guard failure == nil else { return }
                        do {
                            try await delivery.deliver(from: run, events: events)
                        } catch {
                            failure = error
                            run.cancel()
                        }
                    } start: {
                        engine.run(sql: query, parameters: [], settings: limits.settings, listener: $0)
                    }
                    if let failure { throw failure }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { reading.cancel() }
        }
    }
}

// Hands a run's rows on as they reach the core's store. The store keeps them until the run is let go.
nonisolated private struct OracleRowDelivery {
    let rowsPerBatch: UInt64
    let continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    private var set: TableProFFI.ResultSet?
    private var delivered: UInt64 = 0
    private var sentHeader = false

    init(rowsPerBatch: UInt64, continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation) {
        self.rowsPerBatch = rowsPerBatch
        self.continuation = continuation
    }

    mutating func deliver(from run: QueryRun, events: [RunEvent]) async throws {
        if set == nil { set = run.resultSet(index: 0) }
        guard let set else { return }
        if !sentHeader {
            sentHeader = true
            let columns = set.columns()
            _ = await PluginRowStream.deliver(
                .header(PluginStreamHeader(columns: columns.map(\.name), columnTypeNames: columns.map(\.typeName))),
                to: continuation
            )
        }
        let available = set.rowCount()
        while delivered < available, !Task.isCancelled {
            let end = min(delivered + rowsPerBatch, available)
            _ = await PluginRowStream.deliver(.rows(try set.pluginRows(delivered..<end)), to: continuation)
            delivered = end
        }
    }
}

nonisolated private extension RunEvent {
    var bringsRows: Bool {
        switch self {
        case .resultSetStarted, .rowsAppended: true
        default: false
        }
    }
}

nonisolated private extension Duration {
    var seconds: TimeInterval {
        let (seconds, attoseconds) = components
        return TimeInterval(seconds) + TimeInterval(attoseconds) / 1e18
    }
}
