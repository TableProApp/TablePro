import Foundation
import TableProFFI
import TableProPluginKit

nonisolated struct OracleRunLimits: Sendable {
    // What a read with no cap of its own stops at.
    static let emergencyRows = 5_000_000
    static let unboundedRows = UInt64(Int32.max - 1)

    var rows = UInt64(emergencyRows)
    var bytes: Int?

    static func capped(_ rowCap: Int?, bytes: Int? = nil) -> OracleRunLimits {
        guard let rowCap, rowCap > 0 else { return OracleRunLimits(bytes: bytes) }
        return OracleRunLimits(rows: min(UInt64(rowCap), unboundedRows), bytes: bytes)
    }

    // Every row, unless the reader named a number.
    static func streaming(_ rowBudget: Int?) -> RunSettings {
        let rows = rowBudget.map { UInt64(max($0, 1)) }
        return RunSettings(rowLimit: rows, timeoutMs: nil, byteLimit: nil)
    }

    // An unset limit takes the core's own, which is meant for the editor.
    var settings: RunSettings {
        RunSettings(rowLimit: rows, timeoutMs: nil, byteLimit: bytes.map { UInt64(max($0, 1)) } ?? UInt64(Int64.max))
    }
}

// What a run said besides its rows.
nonisolated struct OracleRunReport: Sendable {
    private(set) var rowsAffected = 0
    private(set) var isTruncated = false
    private(set) var output: [String] = []
    private(set) var outputIsTruncated = false
    private(set) var compilationErrors: [OracleCompilationError] = []
    private(set) var compiledUnit: CompiledUnit?
    private(set) var outcome: RunOutcome?
    private(set) var transaction: TransactionStateTag = .unknown

    mutating func apply(_ event: RunEvent) {
        switch event {
        case .commandCompleted(let affected):
            rowsAffected += Int(clamping: affected ?? 0)
        case .resultSetFinished(let index, _, _, let truncation):
            if index == 0, truncation != .complete { isTruncated = true }
        case .notice(let severity, let message, _, let unit):
            note(severity: severity, message: message, unit: unit)
        case .noticeLimitReached:
            outputIsTruncated = true
        case .finished(let outcome, let transaction):
            self.outcome = outcome
            self.transaction = transaction
        case .resultSetStarted, .columnsResolved, .rowsAppended, .rowLimitReached, .byteLimitReached:
            break
        }
    }

    // Nothing more can be asked of a session whose run was stopped, or never said how it ended.
    var leftSessionOpen: Bool {
        switch outcome {
        case .completed, .failed, .timedOut: true
        case .cancelled, nil: false
        }
    }

    private mutating func note(severity: String, message: String, unit: CompiledUnit?) {
        switch severity {
        case "NOTICE":
            output += message.components(separatedBy: "\n")
        case "ERROR":
            guard let error = OracleCompilationError(notice: message) else { return }
            compilationErrors.append(error)
            compiledUnit = compiledUnit ?? unit
        default:
            break
        }
    }

    // Throws what the run ended with, so a caller past this has a statement that did its work.
    func check(heldTransaction: Bool) throws {
        switch outcome {
        case .completed:
            guard !compilationErrors.isEmpty else { return }
            // The server stored the unit, so the statement ran though it failed.
            throw OracleEngineError(
                .queryFailed(OracleCompilationError.message(for: compilationErrors, unit: compiledUnit)),
                statementRanOnServer: true
            )
        case .failed(let info):
            throw OracleEngineErrorMapping(stage: .statement(heldTransaction: heldTransaction)).error(for: info)
        case .cancelled:
            throw CancellationError()
        case .timedOut(let serverCancelled):
            throw OracleEngineError(serverCancelled ? .queryTimedOut : .queryTimedOutUnconfirmed)
        case nil:
            throw OracleEngineError(.connectionClosed)
        }
    }
}

// Follows one run to its end. The core only says that events wait; `events` drains them on the caller's task.
nonisolated final class OracleRunFollower: RunListener {
    private let wakes: AsyncStream<Void>
    private let wake: AsyncStream<Void>.Continuation

    init() {
        (wakes, wake) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(1))
    }

    func eventsPending() {
        wake.yield()
    }

    func follow(_ run: QueryRun, onProgress: ([RunEvent]) async -> Void = { _ in }) async -> OracleRunReport {
        await withTaskCancellationHandler {
            var report = OracleRunReport()
            for await _ in wakes {
                let events = run.drainEvents()
                events.forEach { report.apply($0) }
                await onProgress(events)
                if report.outcome != nil { return report }
            }
            // A cancelled task gets no more wakes, and the run still has to end before the connection takes another.
            _ = try? await run.outcome()
            run.drainEvents().forEach { report.apply($0) }
            return report
        } onCancel: {
            run.cancel()
        }
    }
}

nonisolated extension TableProFFI.ResultSet {
    // A cell reads whole here. The grid's windows flatten control characters.
    func pluginCell(row: UInt64, column: Int, kind: ValueKind) throws -> PluginCellValue {
        let column = UInt32(column)
        if kind == .bytes, let bytes = try cellBytes(row: row, column: column, maxBytes: .max) {
            return .bytes(bytes.bytes)
        }
        return try cellText(row: row, column: column).map { .text($0) } ?? .null
    }

    func pluginRows(_ range: Range<UInt64>, marksUnreadable: Bool = false) throws -> [[PluginCellValue]] {
        let kinds = columns().map(\.valueKind)
        let marks = marksUnreadable && undecodableColumn() != nil
        do {
            return try range.map { row in
                try kinds.indices.map { column in
                    if marks, isUndecodable(row: row, column: UInt32(column)) { return .bytes(Data()) }
                    return try pluginCell(row: row, column: column, kind: kinds[column])
                }
            }
        } catch {
            throw OracleEngineErrorMapping(stage: .statement(heldTransaction: false)).error(for: error)
        }
    }
}
