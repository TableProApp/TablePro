import Foundation
import os
import TableProDatabase
import TableProModels
import TableProQuery
import TableProSQLGrammar

@MainActor
@Observable
final class QueryEditorViewModel {
    nonisolated enum Phase: Sendable {
        case idle
        case running
        case finished
        case truncated(reason: TruncationReason)
        case error(AppError)
    }

    /// What the requests before an early end left behind. Each request commits as it runs, unless the script opened
    /// a transaction of its own, which then holds them.
    nonisolated enum StandingWork: Sendable, Equatable {
        case nothing
        case applied(count: Int)
        case openTransaction
        case abortedTransaction
        /// The session was in a transaction at some point, or cannot say, so whether earlier work stands is not known.
        case unknown
    }

    /// Where a run of several requests ended before its last one finished.
    nonisolated struct ScriptInterruption: Sendable, Equatable {
        nonisolated enum Cause: Sendable, Equatable {
            case failed(sql: String)
            case stopped
            case memoryPressure
        }

        let cause: Cause
        let position: Int
        let total: Int
        let kind: QueryScript.UnitKind
        let standingWork: StandingWork
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "QueryEditorViewModel")
    static let maxBufferedRows = 10_000
    private static let memorySafetyMarginBytes = 64 * 1_024 * 1_024
    private static let budgetCheckInterval = 500

    private let buffer: StreamingResultBuffer
    private let textBudgetBytes: @MainActor () -> Int
    private(set) var phase: Phase = .idle
    private(set) var executionTime: TimeInterval = 0
    private(set) var requestCount = 0
    private(set) var currentRequest = 0
    private(set) var rowsAffectedTotal = 0
    private(set) var interruption: ScriptInterruption?
    private(set) var cutLongValues = false
    var selection = RowSelection()
    // Each request as it went to the server, split again after a statement changed how the session reads literals.
    @ObservationIgnored private(set) var sentStatements: [String] = []
    // The session and the database and schema the result was read on.
    @ObservationIgnored private(set) var resultPlacement: ConnectionCoordinator.TablePlacement?
    @ObservationIgnored private(set) var ranTransactionRollBack = false

    @ObservationIgnored private var unitKind: QueryScript.UnitKind = .statement
    @ObservationIgnored private var runID: UInt64 = 0
    @ObservationIgnored private var fetchTask: Task<Void, Never>?
    @ObservationIgnored private var startedAt: Date?
    @ObservationIgnored private var requestBudget: TextBudget?

    init(
        windowCapacity: Int = QueryEditorViewModel.maxBufferedRows,
        textBudgetBytes: @escaping @MainActor () -> Int = { MemoryPressureMonitor.shared.textBudgetBytes() }
    ) {
        self.buffer = StreamingResultBuffer(capacity: windowCapacity)
        self.textBudgetBytes = textBudgetBytes
    }

    var columns: [ColumnInfo] { buffer.columns }
    var window: RowWindow { buffer.window }
    var statusMessage: String? { buffer.statusMessage }
    var truncationReason: TruncationReason? { buffer.truncation }

    var isRunning: Bool {
        if case .running = phase { return true }
        return false
    }

    /// A run that ended, whatever it produced. A statement that changes no rows yields nothing at all, so the buffer
    /// alone cannot tell a finished run from one that never started.
    var hasOutcome: Bool {
        switch phase {
        case .idle, .running: false
        case .finished, .truncated, .error: true
        }
    }

    var truncationMessage: String? {
        guard let truncationReason else { return nil }
        let shown = buffer.count
        switch truncationReason {
        case .rowCap:
            return CountText.plural(String(localized: "Showing the first %d rows. Add LIMIT to fetch more."), shown)
        case .memoryPressure:
            return shown == 1
                ? String(localized: "Stopped at 1 row to stay within memory limits. Add LIMIT to fetch fewer.")
                : CountText.plural(
                    String(localized: "Stopped at %d rows to stay within memory limits. Add LIMIT to fetch fewer."), shown
                )
        case .cancelled:
            return shown == 1
                ? String(localized: "Stopped. Showing 1 row.")
                : CountText.plural(String(localized: "Stopped. Showing %d rows."), shown)
        case .driverLimit:
            return shown == 1
                ? String(localized: "The database limited the result. Showing 1 row.")
                : CountText.plural(String(localized: "The database limited the result. Showing %d rows."), shown)
        }
    }

    var longValuesNotice: String? {
        cutLongValues ? String(localized: "Some long values are shown in part to stay within memory.") : nil
    }

    // Formats off the main actor: 10,000 rows of JSON take long enough to hold up the screen.
    func exportResults(
        as format: ExportFormat,
        databaseType: DatabaseType,
        driver: (any DatabaseDriver)?,
        availableBytes: Int
    ) async throws -> String {
        try await Self.export(
            rows: buffer.window.rows, columns: buffer.columns, format: format,
            databaseType: databaseType, driver: driver, availableBytes: availableBytes
        )
    }

    @concurrent
    nonisolated private static func export(
        rows: [Row],
        columns: [ColumnInfo],
        format: ExportFormat,
        databaseType: DatabaseType,
        driver: (any DatabaseDriver)?,
        availableBytes: Int
    ) async throws -> String {
        guard resultsFitExport(rows: rows, availableBytes: availableBytes) else {
            throw ClipboardExporter.TooLarge(source: .queryResult)
        }
        return try ClipboardExporter.exportRows(
            columns: columns, rows: rows.map(\.cells), valueTypes: rows.map(\.valueTypes), format: format,
            databaseType: databaseType, driver: driver
        )
    }

    nonisolated enum ResultsExportSource: Sendable {
        case rerun(String)
        case buffered(ExportRowSet)
    }

    var bufferedRowCount: Int { buffer.count }

    // A file wants the whole result, which only running the statement again gives, and only a read may run twice:
    // `INSERT ... RETURNING`, `CALL` or a batch would write again (critic M9). It runs on a connection of its own, so
    // `reproducible` says that connection reads what the session read (`SET @v` then `SELECT @v` does not). Anything
    // else exports the rows shown.
    func resultsExportSource(
        databaseType: DatabaseType,
        runsReadOnly: Bool,
        reproducible: Bool,
        session: SQLSessionLexicalFacts? = nil
    ) throws(ClipboardExporter.IncompleteValues) -> ResultsExportSource {
        if reproducible,
           let statement = Self.rerunnableStatement(
               sentStatements, databaseType: databaseType, runsReadOnly: runsReadOnly, session: session
           ) {
            return .rerun(statement)
        }
        let rows = buffer.window.rows
        return .buffered(try ExportRowSet(
            columns: buffer.columns, cells: rows.map(\.cells), valueTypes: rows.map(\.valueTypes)
        ))
    }

    // `runsReadOnly`: the driver runs the statement in the engine's read-only mode. The classifier alone is not enough,
    // since `SELECT post_payment(42)` reads as a read and its function writes, so without that mode nothing runs twice.
    nonisolated static func rerunnableStatement(
        _ sent: [String],
        databaseType: DatabaseType,
        runsReadOnly: Bool,
        session: SQLSessionLexicalFacts? = nil
    ) -> String? {
        guard runsReadOnly, sent.count == 1, let statement = sent.first,
              !statement.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !SQLWriteClassifier.isWriteQuery(statement, databaseType: databaseType, session: session) else { return nil }
        return statement
    }

    // The export text and the pasteboard's copy of it are held beside the values already on screen.
    nonisolated static func resultsFitExport(rows: [Row], availableBytes: Int) -> Bool {
        let textBytes = rows.reduce(0) { total, row in
            row.cells.reduce(total) { sum, cell in
                guard case .text(let value) = cell else { return sum }
                return sum + value.utf8.count
            }
        }
        return DataBrowserViewModel.exportFits(pendingBytes: textBytes, availableBytes: availableBytes)
    }

    var progressMessage: String {
        guard requestCount > 1 else { return String(localized: "Running query…") }
        switch unitKind {
        case .statement:
            return String.localizedStringWithFormat(String(localized: "Running statement %1$d of %2$d"), currentRequest, requestCount)
        case .batch:
            return String.localizedStringWithFormat(String(localized: "Running batch %1$d of %2$d"), currentRequest, requestCount)
        }
    }

    /// The result of a statement that returns no rows: what it changed, or that it ran.
    var commandMessage: String {
        if rowsAffectedTotal > 0 {
            return CountText.rowsAffected(rowsAffectedTotal)
        }
        if let statusMessage, !statusMessage.isEmpty {
            return statusMessage
        }
        return String(localized: "Query ran successfully")
    }

    /// Only the last request's result is on screen, so a script that ran to the end says how many ran before it.
    var scriptSummary: String? {
        guard requestCount > 1, interruption == nil, QueryExecutionOutcome(phase: phase) == .completed else {
            return nil
        }
        switch unitKind {
        case .statement:
            return String.localizedStringWithFormat(String(localized: "Ran %d statements"), requestCount)
        case .batch:
            return String.localizedStringWithFormat(String(localized: "Ran %d batches"), requestCount)
        }
    }

    var interruptionHeadline: String? {
        guard let interruption else { return nil }
        switch (interruption.cause, interruption.kind) {
        case (.failed, .statement):
            return String.localizedStringWithFormat(
                String(localized: "Statement %1$d/%2$d failed: %3$@"),
                interruption.position, interruption.total, errorMessage ?? ""
            )
        case (.failed, .batch):
            return String.localizedStringWithFormat(
                String(localized: "Batch %1$d/%2$d failed: %3$@"),
                interruption.position, interruption.total, errorMessage ?? ""
            )
        case (.stopped, .statement):
            return String.localizedStringWithFormat(
                String(localized: "Stopped at statement %1$d of %2$d."),
                interruption.position, interruption.total
            )
        case (.stopped, .batch):
            return String.localizedStringWithFormat(
                String(localized: "Stopped at batch %1$d of %2$d."),
                interruption.position, interruption.total
            )
        case (.memoryPressure, .statement):
            return String.localizedStringWithFormat(
                String(localized: "Stopped at statement %1$d of %2$d to stay within memory limits."),
                interruption.position, interruption.total
            )
        case (.memoryPressure, .batch):
            return String.localizedStringWithFormat(
                String(localized: "Stopped at batch %1$d of %2$d to stay within memory limits."),
                interruption.position, interruption.total
            )
        }
    }

    var standingWorkNote: String? {
        guard let interruption else { return nil }
        let earlier: String?
        switch (interruption.standingWork, interruption.kind) {
        case (.openTransaction, _):
            return String(localized: "The transaction on this connection is still open. Commit or roll it back.")
        // A COMMIT in an aborted PostgreSQL block rolls back without an error, so committing is not offered.
        case (.abortedTransaction, _):
            return String(localized: "The transaction on this connection can no longer be committed. Roll it back.")
        case (.unknown, _):
            return nil
        case (.nothing, _):
            earlier = nil
        case (.applied(let count), .statement):
            earlier = count == 1
                ? String(localized: "The statement before it stays applied.")
                : String.localizedStringWithFormat(String(localized: "The %d statements before it stay applied."), count)
        case (.applied(let count), .batch):
            earlier = count == 1
                ? String(localized: "The batch before it stays applied.")
                : String.localizedStringWithFormat(String(localized: "The %d batches before it stay applied."), count)
        }
        // SQL Server carries on past most errors inside a batch and does not say which statements it reached.
        guard interruption.kind == .batch, case .failed = interruption.cause else { return earlier }
        let withinBatch = String(localized: "Any statement in the batch that ran stays applied.")
        return earlier.map { "\($0) \(withinBatch)" } ?? withinBatch
    }

    var failedSQL: String? {
        guard case .failed(let sql) = interruption?.cause else { return nil }
        return sql
    }

    /// The line history keeps for a run that ended early, so a script's row says which request it ended at.
    var interruptionSummary: String? {
        guard let interruptionHeadline else { return nil }
        guard let standingWorkNote else { return interruptionHeadline }
        return "\(interruptionHeadline) \(standingWorkNote)"
    }

    private var errorMessage: String? {
        guard case .error(let error) = phase else { return nil }
        return error.message
    }

    func run(
        driver: DatabaseDriver,
        script: QueryScript,
        maxRows: Int = QueryEditorViewModel.maxBufferedRows,
        enforcesReadOnly: Bool = false,
        placement: ConnectionCoordinator.TablePlacement? = nil
    ) async {
        fetchTask?.cancel()
        let options = StreamOptions(
            textTruncationBytes: 4_096,
            inlineBinary: false,
            maxRows: maxRows,
            lazyContext: nil,
            enforcesReadOnly: enforcesReadOnly
        )
        runID &+= 1
        let run = runID
        phase = .running
        selection.end()
        sentStatements = []
        resultPlacement = placement
        buffer.reset()
        executionTime = 0
        rowsAffectedTotal = 0
        interruption = nil
        requestBudget = nil
        cutLongValues = false
        ranTransactionRollBack = false
        unitKind = script.unitKind
        requestCount = script.requestCount
        currentRequest = 0
        startedAt = Date()

        let task = Task { [weak self] in
            guard let self else { return }
            await self.runRequests(of: script, run: run, driver: driver, options: options)
        }
        fetchTask = task
        await task.value
    }

    func stop() {
        guard case .running = phase else { return }
        buffer.markTruncated(.cancelled)
        fetchTask?.cancel()
    }

    func reset() {
        runID &+= 1
        fetchTask?.cancel()
        selection.end()
        buffer.reset()
        executionTime = 0
        rowsAffectedTotal = 0
        interruption = nil
        requestBudget = nil
        cutLongValues = false
        ranTransactionRollBack = false
        requestCount = 0
        currentRequest = 0
        phase = .idle
    }

    nonisolated func handlePressure(_ level: MemoryPressureMonitor.Level) async {
        await MainActor.run {
            switch level {
            case .normal:
                return
            case .warning, .critical:
                guard case .running = self.phase else { return }
                Self.logger.warning("Memory pressure: stopping query stream to stay within limits")
                self.buffer.markTruncated(.memoryPressure)
                self.fetchTask?.cancel()
                self.phase = .truncated(reason: .memoryPressure)
            }
        }
    }

    /// Runs each request only after the one before it has finished, and none after Stop, a failure or memory
    /// pressure. A driver's interrupt reaches only a statement that is running, so the check before each request is
    /// what keeps a stopped script from going on.
    ///
    /// The session's transaction state is read after each request finishes, while the connection is idle: a stopped
    /// request may still hold the driver, and reading it then would wait for the statement Stop is meant to end.
    private func runRequests(of initial: QueryScript, run: UInt64, driver: DatabaseDriver, options: StreamOptions) async {
        var script = initial
        var index = 0
        var position = 0
        var observedStates: [DriverTransactionState] = []
        while script.units.indices.contains(index) {
            let unit = script.units[index]
            for _ in 0..<max(unit.repeatCount, 1) {
                guard isRunning, !Task.isCancelled else {
                    settleStopped(atRequest: position + 1, run: run, observedStates: observedStates)
                    return
                }
                position += 1
                currentRequest = position
                sentStatements.append(unit.sql)
                if position > 1 {
                    buffer.reset()
                }
                do {
                    guard try await stream(unit.sql, driver: driver, options: options) else {
                        settleStopped(atRequest: position, run: run, observedStates: observedStates)
                        return
                    }
                    rowsAffectedTotal += buffer.rowsAffected ?? 0
                    if run == runID, script.statements(in: unit).contains(where: {
                        TransactionRollBackClassifier.rollsBackTransaction(
                            $0, grammar: script.lexicalGrammar, statusMessage: buffer.statusMessage
                        )
                    }) {
                        ranTransactionRollBack = true
                    }
                } catch is CancellationError {
                    settleStopped(atRequest: position, run: run, observedStates: observedStates)
                    return
                } catch where Task.isCancelled || !isRunning {
                    // Stop interrupts the statement, and the driver may answer with its interrupt error.
                    settleStopped(atRequest: position, run: run, observedStates: observedStates)
                    return
                } catch {
                    let stateAfterFailure = requestCount > 1 ? await driver.sessionTransactionState() : .unknown
                    settleFailed(
                        error,
                        sql: unit.sql,
                        atRequest: position,
                        run: run,
                        standingWork: Self.standingWork(
                            before: position, observedStates: observedStates, now: stateAfterFailure
                        )
                    )
                    return
                }
                if requestCount > 1 {
                    observedStates.append(await driver.sessionTransactionState())
                }
            }
            if script.units.indices.contains(index + 1),
               let rest = await replannedIfSessionChanged(script, after: index, driver: driver) {
                script = rest
                index = 0
                requestCount = position + rest.requestCount
                continue
            }
            index += 1
        }
        guard run == runID else { return }
        buffer.flush()
        finalizeTiming()
        settleLongValues()
        resolvePhase()
    }

    /// A statement such as `SET sql_mode = 'NO_BACKSLASH_ESCAPES'` changes how the server reads every literal after
    /// it, so the rest of the text is split again by what the session now says.
    private func replannedIfSessionChanged(
        _ script: QueryScript,
        after index: Int,
        driver: DatabaseDriver
    ) async -> QueryScript? {
        guard script.unitKind == .statement else { return nil }
        let facts = await driver.sessionLexicalFacts()
        guard facts != script.session else { return nil }
        return script.replanned(after: index, session: facts)
    }

    /// False when the request was cut short: by Stop, by memory pressure, or by another query that took over the
    /// connection, whose driver then ends this stream as cancelled.
    private func stream(_ sql: String, driver: DatabaseDriver, options: StreamOptions) async throws -> Bool {
        // Only this request's rows stay on screen, so it gets a budget of its own, sized from the headroom now.
        let budget = TextBudget(bytes: textBudgetBytes())
        requestBudget = budget
        var requestOptions = options
        requestOptions.textBudget = budget
        var sinceBudgetCheck = 0
        for try await element in driver.executeStreaming(query: sql, options: requestOptions) {
            if Task.isCancelled { return false }
            buffer.apply(element)
            guard case .row = element else { continue }
            sinceBudgetCheck += 1
            if sinceBudgetCheck >= Self.budgetCheckInterval {
                sinceBudgetCheck = 0
                if isMemoryConstrained() {
                    buffer.markTruncated(.memoryPressure)
                    return false
                }
            }
        }
        if case .cancelled? = buffer.truncation { return false }
        return !Task.isCancelled
    }

    /// A run that Clear or a newer run replaced settles nothing, so its late end cannot overwrite what replaced it.
    private func settleStopped(atRequest position: Int, run: UInt64, observedStates: [DriverTransactionState]) {
        guard run == runID else { return }
        buffer.flush()
        finalizeTiming()
        settleLongValues()
        let reason = buffer.truncation ?? .cancelled
        if requestCount > 1 {
            let cause: ScriptInterruption.Cause
            if case .memoryPressure = reason {
                cause = .memoryPressure
            } else {
                cause = .stopped
            }
            interruption = ScriptInterruption(
                cause: cause,
                position: min(position, requestCount),
                total: requestCount,
                kind: unitKind,
                standingWork: Self.standingWork(
                    before: position, observedStates: observedStates, now: observedStates.last ?? .unknown
                )
            )
        }
        phase = .truncated(reason: reason)
    }

    private func settleFailed(
        _ error: Error,
        sql: String,
        atRequest position: Int,
        run: UInt64,
        standingWork: StandingWork
    ) {
        guard run == runID else { return }
        buffer.flush()
        finalizeTiming()
        settleLongValues()
        if requestCount > 1 {
            interruption = ScriptInterruption(
                cause: .failed(sql: sql),
                position: position,
                total: requestCount,
                kind: unitKind,
                standingWork: standingWork
            )
        }
        phase = .error(classify(error: error))
    }

    /// Earlier requests stand only when the session was seen outside a transaction after every one of them: a
    /// script's own `BEGIN` and `ROLLBACK` leaves an idle session with nothing kept, and an engine that cannot say
    /// leaves nothing certain.
    private static func standingWork(
        before position: Int,
        observedStates: [DriverTransactionState],
        now: DriverTransactionState
    ) -> StandingWork {
        if now == .abortedTransaction { return .abortedTransaction }
        if now == .explicitTransaction || now == .implicitTransaction { return .openTransaction }
        guard now == .idle, observedStates.allSatisfy({ $0 == .idle }) else { return .unknown }
        return position > 1 ? .applied(count: position - 1) : .nothing
    }

    private func isMemoryConstrained() -> Bool {
        !MemoryPressureMonitor.shared.hasHeadroom(forBytes: Self.memorySafetyMarginBytes)
    }

    private func resolvePhase() {
        if let reason = buffer.truncation {
            phase = .truncated(reason: reason)
        } else if case .running = phase {
            phase = .finished
        }
    }

    private func settleLongValues() {
        cutLongValues = requestBudget?.hasRefused ?? false
    }

    private func finalizeTiming() {
        if let startedAt {
            executionTime = Date().timeIntervalSince(startedAt)
        }
    }

    private func classify(error: Error) -> AppError {
        let context = ErrorContext(operation: "executeQuery")
        return ErrorClassifier.classify(error, context: context)
    }
}
