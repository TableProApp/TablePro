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
            var result = PluginQueryResult(
                columns: columns,
                columnTypeNames: columnTypeNames,
                rows: try set.map { try $0.pluginRows(0..<$0.rowCount()) } ?? [],
                rowsAffected: report.rowsAffected,
                timing: timing,
                isTruncated: report.isTruncated,
                columnMeta: OracleColumnClass.resultMeta(columns: columns, typeNames: columnTypeNames)
            )
            result.unreadableColumn = set?.undecodableColumn().map { columns[Int($0)] }
            return result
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
        limits: OracleRunLimits = OracleRunLimits(),
        isPersonsStatement: Bool = false
    ) async throws -> FinishedRun {
        let engine = try openEngine()
        return try await follow(statement: sql, isPersonsStatement: isPersonsStatement) {
            engine.run(sql: sql, parameters: parameters, settings: limits.settings, listener: $0)
        }
    }

    func follow(
        statement: String,
        isPersonsStatement: Bool = false,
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
            }
        }
        settle(report, heldTransaction: heldTransaction)
        note(.of(statement))
        let total = (clock.now - started).seconds
        await noteHeldRows(after: report, isPersonsStatement: isPersonsStatement)
        try report.check(heldTransaction: heldTransaction)
        return FinishedRun(
            report: report,
            set: run.resultSet(index: 0),
            timing: PluginQueryTiming(total: total, firstRow: firstRow)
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
        #if !os(iOS)
        state.withLockUnchecked { if $0.isStarting { $0.startupCommands.append(query) } }
        #endif
        guard context.isHostCleanup else {
            if context.usesListedObjects { try await requireOneContainer() }
            return try await follow(query).result()
        }
        // Cleanup reaches the server whatever a Stop did to this task.
        return try await Task { try await self.follow(query).result() }.value
    }

    // The host's health check is `SELECT 1`, which a server before 23ai refuses.
    private func healthCheck(_ query: String) async throws -> PluginQueryResult? {
        guard Self.lacksFrom(query, on: serverRelease) else { return nil }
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

    private static func lacksFrom(_ query: String, on release: OracleServerRelease?) -> Bool {
        release?.selectsWithoutFrom != true
            && query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "select 1"
    }

    static func readable(_ query: String, on release: OracleServerRelease?) -> String {
        lacksFrom(query, on: release) ? "SELECT 1 FROM SYS.DUAL" : query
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
        if context.usesListedObjects { try await requireOneContainer() }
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
            Self.readable(query, on: serverRelease),
            parameters: OracleEngineParameters.parameters(parameters ?? [], context: context),
            limits: .capped(rowCap, bytes: context.resultByteLimit),
            isPersonsStatement: true
        )
    }

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        try await follow(Self.readable(query, on: serverRelease), limits: .capped(max(rowCap, 1)), isPersonsStatement: true)
            .result()
    }

    func fetchServerOutput() async throws -> PluginServerOutput {
        state.withLockUnchecked { $0.output.drain() }
    }

    // MARK: - Streaming

    // For a file or another table, where an empty cell would pass for the value.
    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamRows(query: query, context: PluginStatementContext())
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        rowStream(
            query: query, rowsPerBatch: 1_000, rowBudget: nil, refusesUnreadable: true,
            usesListedObjects: context.usesListedObjects
        )
    }

    // Each row on its own, for the iOS grid, which cuts every value for display as it arrives. A value that couldn't be
    // read arrives as bytes, which the grid neither edits nor exports.
    func streamEachRow(query: String, rowBudget: Int?) -> AsyncThrowingStream<PluginStreamElement, Error> {
        rowStream(
            query: query, rowsPerBatch: 1, rowBudget: rowBudget, refusesUnreadable: false, usesListedObjects: false
        )
    }

    // The server waits while the reader does, so a table of any size passes through without being held.
    private func rowStream(
        query: String,
        rowsPerBatch: UInt64,
        rowBudget: Int?,
        refusesUnreadable: Bool,
        usesListedObjects: Bool
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginRowStream.makeBounded { continuation, abort in
            let reading = Task {
                do {
                    var delivery = OracleRowDelivery(rowsPerBatch: rowsPerBatch, refusesUnreadable: refusesUnreadable) {
                        _ = await PluginRowStream.deliver($0, to: continuation)
                    }
                    if usesListedObjects { try await self.requireOneContainer() }
                    try await self.read(query, rowBudget: rowBudget, into: &delivery)
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { reading.cancel() }
        }
    }

    private func read(_ query: String, rowBudget: Int?, into delivery: inout OracleRowDelivery) async throws {
        try Task.checkCancellation()
        let heldTransaction = state.withLockUnchecked { $0.holdsTransaction }
        let query = Self.readable(query, on: serverRelease)
        let rows = try openEngine().stream(sql: query, parameters: [], settings: OracleRunLimits.streaming(rowBudget))
        var report = OracleRunReport()
        var failure: (any Error)?
        // Read to its end even once stopped: the connection takes no other statement before that.
        try await withTaskCancellationHandler {
            try await stoppable(by: { rows.cancel() }) {
                while let part = try await OracleEngineCall.run(statementStage, { _ in try await rows.next() }) {
                    if case .event(let event) = part { report.apply(event) }
                    guard failure == nil else { continue }
                    do {
                        try await delivery.deliver(part)
                    } catch {
                        failure = error
                        rows.cancel()
                    }
                }
            }
        } onCancel: {
            rows.cancel()
        }
        settle(report, heldTransaction: heldTransaction)
        note(.of(query))
        await noteHeldRows(after: report, isPersonsStatement: false)
        if let failure { throw failure }
        try report.check(heldTransaction: heldTransaction)
    }
}

nonisolated private extension PluginStatementContext {
    // Written by the app, unlike a statement of the person's, an agent's or a file's.
    var usesListedObjects: Bool { !isTyped && origin == .app && allowsServerCode }
}

// Hands the first result set on. A cursor's columns can get their types after the set began, so the header waits for the
// rows.
nonisolated struct OracleRowDelivery {
    let rowsPerBatch: UInt64
    let refusesUnreadable: Bool
    let send: @Sendable (PluginStreamElement) async -> Void
    private var header: PluginStreamHeader?
    private var sentHeader = false

    init(
        rowsPerBatch: UInt64,
        refusesUnreadable: Bool = false,
        send: @escaping @Sendable (PluginStreamElement) async -> Void
    ) {
        self.rowsPerBatch = rowsPerBatch
        self.refusesUnreadable = refusesUnreadable
        self.send = send
    }

    mutating func deliver(_ part: EngineStreamPart) async throws {
        switch part {
        case .event(.resultSetStarted(let index, let columns)), .event(.columnsResolved(let index, let columns)):
            guard index == 0, !sentHeader else { return }
            header = PluginStreamHeader(columns: columns.map(\.name), columnTypeNames: columns.map(\.typeName))
        case .event(.resultSetFinished(0, _, _, _)):
            await sendHeader()
        case .event:
            break
        case .rows(let set):
            guard set.index() == 0 else { return }
            if refusesUnreadable, let column = set.undecodableColumn() {
                throw OracleEngineError(.valueNotExported(column: set.columns()[Int(column)].name))
            }
            await sendHeader()
            var start: UInt64 = 0
            while start < set.rowCount(), !Task.isCancelled {
                let end = min(start + rowsPerBatch, set.rowCount())
                await send(.rows(try set.pluginRows(start..<end, marksUnreadable: !refusesUnreadable)))
                start = end
            }
        }
    }

    private mutating func sendHeader() async {
        guard !sentHeader, let header else { return }
        sentHeader = true
        await send(.header(header))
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
