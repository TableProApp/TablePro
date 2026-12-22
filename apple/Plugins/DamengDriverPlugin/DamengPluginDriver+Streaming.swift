import Foundation
import os
import TableProDamengCore
import TableProPluginKit
import TableProSQLGrammar

extension DamengPluginDriver {
    static let streamBatchRows = 2_000

    // The last statement of the text streams; any before it run first, as a script does.
    func rowStream(query: String, hostSplit: Bool) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginRowStream.makeBounded { continuation, abort in
            let task = Task {
                do {
                    try await self.streamScript(query, hostSplit: hostSplit, continuation: continuation, abort: abort)
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { task.cancel() }
        }
    }

    private func streamScript(
        _ query: String,
        hostSplit: Bool,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation,
        abort: PluginStreamAbort
    ) async throws {
        let statements = DamengScriptSplitter.statements(
            in: query, backslashEscapes: textEscaping == .backslashEscape, hostSplit: hostSplit
        )
        guard let last = statements.last else {
            throw DamengError(message: String(localized: "This Dameng script contains no statement to run."))
        }
        let action = connection.beginAction()
        defer { connection.endAction(action) }
        for statement in statements.dropLast() {
            _ = try await executeWithReconnect(
                query: statement,
                parameters: [],
                rowCap: nil,
                replay: replayPolicy(for: statement),
                followsCode: true,
                action: action
            )
        }
        let source = statements.count > 1 ? last : query
        let replay = replayPolicy(for: source)
        try refuseWriteOutsideLostTransaction(replay)
        let held = transactionHold
        var policy = replay
        defer { forgetCatalogIfChanged(by: source) }
        let header = DamengStreamHeaderGate()
        do {
            try await streamFollowingCode(
                source, replay: replay, policy: &policy, action: action, continuation: continuation, abort: abort,
                header: header
            )
        } catch let error as DamengError where error.closedConnection && held == .open {
            throw transactionLost()
        } catch let error as DamengError where !header.wasDelivered && mayReplay(error, policy: policy) {
            try await reconnect()
            // The rebuilt session reads its own catalog: the first attempt may have died before it could.
            try await streamFollowingCode(
                source, replay: replay, policy: &policy, action: action, continuation: continuation, abort: abort,
                header: header, retrying: error
            )
        }
    }

    // `policy` keeps what the catalog made of the statement for the caller's decision to run it again.
    private func streamFollowingCode(
        _ source: String,
        replay: DamengReplayPolicy,
        policy: inout DamengReplayPolicy,
        action: UInt64,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation,
        abort: PluginStreamAbort,
        header: DamengStreamHeaderGate,
        retrying lostAttempt: DamengError? = nil
    ) async throws {
        policy = replay
        let reach = try await codeReach(of: source, action: action)
        if reach.runsCode { policy = .reportFailure }
        // The first attempt may have run code a catalog cached before it was created did not show.
        if let lostAttempt, policy != .replayable { throw lostAttempt }
        let effective = policy
        try refuseWriteOutsideLostTransaction(effective)
        let started = connection.statementsStarted
        defer { if connection.statementsStarted != started { noteStatementRan(replay: effective, reach: reach) } }
        try await followingSession(source, replay: effective, reach: reach, action: action) {
            try await streamStatement(source, action: action, continuation: continuation, abort: abort, header: header)
        }
    }

    private func streamStatement(
        _ statement: String,
        action: UInt64,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation,
        abort: PluginStreamAbort,
        header: DamengStreamHeaderGate
    ) async throws {
        let opened = connection.currentEpoch
        // Set only when a Stop cut the rows short: one landing after the last batch leaves the result whole.
        let stopped = OSAllocatedUnfairLock(initialState: false)
        // A consumer that holds the stream without reading leaves the bridge waiting here, so a Stop and a disconnect
        // have to end the wait themselves: neither reaches the bridge until this callback returns.
        let stops: @Sendable () -> Bool = { [connection] in
            if connection.isStopped(action) {
                stopped.withLock { $0 = true }
            }
            return abort.isAborted || stopped.withLock { $0 } || connection.isClosed(since: opened)
        }
        let final = try await connection.stream(
            statement,
            binds: [],
            batchRows: Self.streamBatchRows,
            batchBytes: PluginRowBatcher.defaultByteLimit,
            action: action
        ) { batch in
            guard !stops() else { return false }
            if header.claim() {
                let first = PluginStreamElement.header(
                    PluginStreamHeader(columns: batch.columns, columnTypeNames: batch.columnTypeNames)
                )
                guard PluginRowStream.deliverBlocking(first, to: continuation, stops: stops) else {
                    return false
                }
            }
            guard !batch.rows.isEmpty else { return true }
            return PluginRowStream.deliverBlocking(.rows(batch.rows), to: continuation, stops: stops)
        }
        recordServerOutput(final.outputLines)
        if stopped.withLock({ $0 }) || abort.isAborted {
            throw CancellationError()
        }
        if connection.isClosed(since: opened) {
            throw DamengError(message: String(localized: "The Dameng connection is closed."), closedConnection: true)
        }
        try rejectInvalidObject(warningCode: final.warningCode)
        if header.claim() {
            continuation.yield(.header(PluginStreamHeader(columns: [], columnTypeNames: [])))
        }
    }
}

// Set from the connection's queue while the stream runs, read by the task that owns the stream.
final class DamengStreamHeaderGate: @unchecked Sendable {
    private let lock = NSLock()
    private var delivered = false

    var wasDelivered: Bool { lock.withLock { delivered } }

    func claim() -> Bool {
        lock.withLock {
            guard !delivered else { return false }
            delivered = true
            return true
        }
    }
}
