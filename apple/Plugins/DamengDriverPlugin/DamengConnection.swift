import CDameng
import Foundation
import TableProDamengCore
import TableProPluginKit

struct DamengRawResult: Sendable {
    let columns: [String]
    let columnTypeNames: [String]
    let rows: [[PluginCellValue]]
    let rowsAffected: Int
    let executionTime: TimeInterval
    let isTruncated: Bool
    let outputLines: [String]
    let warningCode: Int32
}

enum DamengBind: Sendable, Equatable {
    case null
    case text(String)
    case bytes(Data)
}

final class DamengConnection: @unchecked Sendable {
    private enum TransactionCommand: Sendable {
        case begin
        case commit
        case rollback
    }

    private let queue = DispatchQueue(label: "com.TablePro.dameng.connection", qos: .userInitiated)
    private let stateLock = NSLock()
    private var rawConnection: OpaquePointer?
    private var queryTimeoutSeconds = 0
    private var tickets = DamengStatementTickets()
    // Names the server session the handle holds. A transaction lives in one session and ends with it.
    private var session: UInt64 = 0
    private var startedStatements: UInt64 = 0

    // Fences a connect against every state change while it was in flight: a disconnect can land between its round
    // trips, and adopting afterwards would revive a connection the caller already closed.
    private var epoch: UInt64 = 0

    deinit {
        let handle = rawConnection
        let cleanupQueue = queue
        rawConnection = nil
        if let handle {
            let closing = DamengHandle(pointer: handle)
            cleanupQueue.async { tp_dm_disconnect(closing.pointer) }
        }
    }

    func connect(
        host: String,
        port: Int,
        username: String,
        password: String,
        timeoutMilliseconds: Int = DamengConnectTimeout.defaultMilliseconds,
        messageLanguage: Int32 = Int32(TP_DM_LANGUAGE_ENGLISH),
        sessionTimeZoneMinutes: Int32,
        tls: DamengTLSSettings
    ) async throws {
        guard let port = UInt16(exactly: port), port > 0 else {
            throw DamengError(message: String(localized: "The Dameng port must be between 1 and 65535."))
        }
        let attempt = invalidateAttempts()
        let timeout = min(max(timeoutMilliseconds, 1), DamengConnectTimeout.maximumMilliseconds)
        let gate = DamengConnectGate()
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                gate.arm(continuation)
                queue.async {
                    let outcome = Result<Void, any Error> {
                        var rawError: OpaquePointer?
                        let connection = Self.dial(
                            host: host,
                            port: port,
                            username: username,
                            password: password,
                            timeoutMilliseconds: UInt64(timeout),
                            messageLanguage: messageLanguage,
                            sessionTimeZoneMinutes: sessionTimeZoneMinutes,
                            tls: tls,
                            error: &rawError
                        )
                        guard let connection else {
                            throw Self.failure(from: rawError)
                        }
                        guard self.adopt(connection, attempt: attempt) else {
                            tp_dm_disconnect(connection)
                            throw DamengError(
                                message: String(localized: "The Dameng connection is closed."),
                                closedConnection: true
                            )
                        }
                    }
                    gate.finish(with: outcome)
                }
                DispatchQueue.global(qos: .userInitiated).asyncAfter(
                    deadline: .now() + .milliseconds(timeout)
                ) { [weak self] in
                    gate.fail(
                        DamengError(message: String(localized: "Timed out while connecting to the Dameng server"))
                    ) {
                        self?.abandon(attempt: attempt)
                    }
                }
            }
        } onCancel: {
            gate.fail(CancellationError()) { [weak self] in
                self?.abandon(attempt: attempt)
            }
        }
    }

    private static func dial(
        host: String,
        port: UInt16,
        username: String,
        password: String,
        timeoutMilliseconds: UInt64,
        messageLanguage: Int32,
        sessionTimeZoneMinutes: Int32,
        tls: DamengTLSSettings,
        error rawError: inout OpaquePointer?
    ) -> OpaquePointer? {
        let host = Array(host.utf8)
        let username = Array(username.utf8)
        let password = Array(password.utf8)
        let serverName = Array((tls.serverName ?? "").utf8)
        let anchors = tls.anchors.map { $0 as CFArray }
        let chain = tls.chain.isEmpty ? nil : tls.chain as CFArray
        return host.withUnsafeBufferPointer { host in
            username.withUnsafeBufferPointer { username in
                password.withUnsafeBufferPointer { password in
                    serverName.withUnsafeBufferPointer { serverName in
                        var options = TpDmConnectOptions(
                            host: host.baseAddress,
                            host_length: host.count,
                            port: port,
                            username: username.baseAddress,
                            username_length: username.count,
                            password: password.baseAddress,
                            password_length: password.count,
                            connect_timeout_millis: timeoutMilliseconds,
                            message_language: messageLanguage,
                            session_time_zone_minutes: sessionTimeZoneMinutes,
                            tls_mode: tls.mode,
                            tls_server_name: serverName.baseAddress,
                            tls_server_name_length: serverName.count,
                            tls_anchor_certificates: anchors.map { Unmanaged.passUnretained($0) },
                            tls_client_identity: tls.identity.map { Unmanaged.passUnretained($0) },
                            tls_client_certificate_chain: chain.map { Unmanaged.passUnretained($0) }
                        )
                        // The bridge retains what it keeps; these locals outlive the call.
                        return withExtendedLifetime((anchors, chain, tls)) {
                            tp_dm_connect(&options, &rawError)
                        }
                    }
                }
            }
        }
    }

    func disconnect() {
        invalidateAttempts()
    }

    var isOpen: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return rawConnection != nil
    }

    // Counts work that reached the bridge, so a caller can tell a statement that ran from one refused before it.
    var statementsStarted: UInt64 {
        stateLock.lock()
        defer { stateLock.unlock() }
        return startedStatements
    }

    // Nil once the handle is retired: a lost or replaced session took its transaction with it.
    var openSession: UInt64? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return rawConnection == nil ? nil : session
    }

    var currentEpoch: UInt64 {
        stateLock.lock()
        defer { stateLock.unlock() }
        return epoch
    }

    func isClosed(since opened: UInt64) -> Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return epoch != opened
    }

    // One user request: every statement it sends, so a Stop between two of them still ends it.
    func beginAction() -> UInt64 {
        stateLock.lock()
        defer { stateLock.unlock() }
        return tickets.beginAction()
    }

    func endAction(_ action: UInt64) {
        stateLock.lock()
        defer { stateLock.unlock() }
        tickets.endAction(action)
    }

    func isStopped(_ action: UInt64) -> Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return tickets.isStopped(action)
    }

    // A user's Stop: connection-scoped by contract, so it ends the action on the wire.
    func stop() {
        stateLock.lock()
        defer { stateLock.unlock() }
        guard tickets.stop(), let handle = rawConnection else { return }
        tp_dm_cancel(handle)
    }

    func applyQueryTimeout(seconds: Int) {
        stateLock.lock()
        defer { stateLock.unlock() }
        queryTimeoutSeconds = PluginQueryTimeout.boundedSeconds(seconds)
    }

    private func timeoutSeconds() -> UInt32 {
        stateLock.lock()
        defer { stateLock.unlock() }
        return UInt32(clamping: max(0, queryTimeoutSeconds))
    }

    static func fetchLimit(_ rowCap: Int?) -> Int {
        guard let rowCap, rowCap > 0 else { return PluginRowLimits.emergencyMax }
        return min(rowCap, PluginRowLimits.emergencyMax)
    }

    // The epoch stays: nothing asked the driver to stop, so a reconnect already in flight keeps its claim. Bumping it
    // let a second statement failing on the same dead connection cancel the rebuild recovering it.
    private func retireHandle() {
        stateLock.lock()
        let handle = rawConnection
        rawConnection = nil
        stateLock.unlock()
        dispose(handle)
    }

    @discardableResult
    private func invalidateAttempts() -> UInt64 {
        stateLock.lock()
        let handle = rawConnection
        rawConnection = nil
        epoch &+= 1
        tickets.reset()
        let attempt = epoch
        stateLock.unlock()
        dispose(handle)
        return attempt
    }

    private func abandon(attempt: UInt64) {
        stateLock.lock()
        guard epoch == attempt else {
            stateLock.unlock()
            return
        }
        let handle = rawConnection
        rawConnection = nil
        epoch &+= 1
        tickets.reset()
        stateLock.unlock()
        dispose(handle)
    }

    // `tp_dm_disconnect` frees what `tp_dm_cancel` reads. The pointer is cleared under `stateLock` before this runs and
    // the cancel path reads it under the same lock, so the two never overlap. The close runs on the queue, behind any
    // statement still using the handle.
    private func dispose(_ handle: OpaquePointer?) {
        guard let handle else { return }
        let closing = DamengHandle(pointer: handle)
        queue.async { tp_dm_disconnect(closing.pointer) }
    }

    private func adopt(_ connection: OpaquePointer, attempt: UInt64) -> Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        guard epoch == attempt, rawConnection == nil else { return false }
        rawConnection = connection
        session &+= 1
        return true
    }

    // The bridge already closed its client, so the handle is retired to keep the Swift state honest.
    private func releaseIfConnectionLost(_ error: any Error) {
        let lost = (error as? DamengError)?.closedConnection == true
            || (error as? DamengStatementCancelled)?.closedConnection == true
        guard lost else { return }
        retireHandle()
    }

    func ping() async throws {
        try await run {
            let connection = try self.connectedPointer()
            var rawError: OpaquePointer?
            guard tp_dm_ping(connection, &rawError) else {
                throw Self.failure(from: rawError)
            }
        }
    }

    func execute(
        _ statement: String,
        binds: [DamengBind],
        rowCap: Int?,
        budget: DamengReadBudget,
        action: UInt64
    ) async throws -> DamengRawResult {
        let timeout = timeoutSeconds()
        return try await run(action: action) {
            let connection = try self.connectedPointer()
            var rawError: OpaquePointer?
            let rawResult = Self.withStatement(statement, binds: binds) { sql, params in
                tp_dm_execute(
                    connection,
                    sql.baseAddress,
                    sql.count,
                    params.baseAddress,
                    params.count,
                    Self.fetchLimit(rowCap),
                    budget.bridgeByteLimit,
                    timeout,
                    &rawError
                )
            }
            guard let rawResult else {
                throw Self.failure(from: rawError)
            }
            defer { tp_dm_result_free(rawResult) }
            return try Self.decode(rawResult)
        }
    }

    // One queue job owns the whole stream: a statement run in between would close the server's cursor under it.
    func stream(
        _ statement: String,
        binds: [DamengBind],
        batchRows: Int,
        batchBytes: Int,
        action: UInt64,
        onBatch: @escaping @Sendable (DamengRawResult) -> Bool
    ) async throws -> DamengRawResult {
        let timeout = timeoutSeconds()
        return try await run(action: action) {
            let connection = try self.connectedPointer()
            let sink = DamengBatchSink(onBatch: onBatch)
            var rawError: OpaquePointer?
            let rawResult = withExtendedLifetime(sink) {
                Self.withStatement(statement, binds: binds) { sql, params in
                    tp_dm_stream(
                        connection,
                        sql.baseAddress,
                        sql.count,
                        params.baseAddress,
                        params.count,
                        max(1, batchRows),
                        max(1, batchBytes),
                        timeout,
                        Unmanaged.passUnretained(sink).toOpaque(),
                        { context, batch in
                            guard let context, let batch else { return false }
                            return Unmanaged<DamengBatchSink>.fromOpaque(context).takeUnretainedValue().receive(batch)
                        },
                        &rawError
                    )
                }
            }
            if let error = sink.failure {
                if let rawResult { tp_dm_result_free(rawResult) }
                if let rawError { tp_dm_error_free(rawError) }
                throw error
            }
            guard let rawResult else {
                throw Self.failure(from: rawError)
            }
            defer { tp_dm_result_free(rawResult) }
            return try Self.decode(rawResult)
        }
    }

    // The session the transaction began on.
    func beginTransaction() async throws -> UInt64 {
        try await transactionOperation(.begin)
    }

    func commitTransaction() async throws {
        try await transactionOperation(.commit)
    }

    func rollbackTransaction() async throws {
        try await transactionOperation(.rollback)
    }

    @discardableResult
    private func transactionOperation(_ command: TransactionCommand) async throws -> UInt64 {
        try await run {
            let (connection, session) = try self.connectedSession()
            var rawError: OpaquePointer?
            let succeeded = switch command {
            case .begin:
                tp_dm_begin(connection, &rawError)
            case .commit:
                tp_dm_commit(connection, &rawError)
            case .rollback:
                tp_dm_rollback(connection, &rawError)
            }
            guard succeeded else {
                throw Self.failure(from: rawError)
            }
            return session
        }
    }

    private func connectedPointer() throws -> OpaquePointer {
        try connectedSession().connection
    }

    private func connectedSession() throws -> (connection: OpaquePointer, session: UInt64) {
        stateLock.lock()
        defer { stateLock.unlock() }
        guard let rawConnection else {
            throw DamengError(
                message: String(localized: "The Dameng connection is closed."),
                closedConnection: true
            )
        }
        return (rawConnection, session)
    }

    // Each call takes a ticket so a cancellation reaches its own statement and no other (`DamengStatementTickets`).
    // Work with no action, such as a COMMIT, is left to finish by a Stop.
    private func run<T: Sendable>(
        action: UInt64? = nil,
        _ operation: @escaping @Sendable () throws -> T
    ) async throws -> T {
        let ticket = issueTicket(action: action)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                queue.async {
                    guard self.beginExecuting(ticket) else {
                        continuation.resume(throwing: CancellationError())
                        return
                    }
                    var outcome = Result(catching: operation)
                    if case .failure(let error) = outcome {
                        self.releaseIfConnectionLost(error)
                        if error is DamengStatementCancelled {
                            outcome = .failure(CancellationError())
                        }
                    }
                    // Retired before the caller resumes, so a late cancellation cannot reach a finished statement.
                    self.finishExecuting(ticket)
                    continuation.resume(with: outcome)
                }
            }
        } onCancel: {
            self.cancel(ticket)
        }
    }

    private func issueTicket(action: UInt64?) -> UInt64 {
        stateLock.lock()
        defer { stateLock.unlock() }
        return tickets.issue(action: action)
    }

    // The bridge keeps a cancel set until it is reset, so one arriving before the statement is sent still stops it.
    // Reset here, under the lock every cancel takes, a cancel can only belong to the statement starting now.
    private func beginExecuting(_ ticket: UInt64) -> Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        guard tickets.beginExecuting(ticket) else { return false }
        startedStatements &+= 1
        if let rawConnection { tp_dm_cancel_reset(rawConnection) }
        return true
    }

    private func finishExecuting(_ ticket: UInt64) {
        stateLock.lock()
        defer { stateLock.unlock() }
        tickets.finishExecuting(ticket)
    }

    // Held across the call because the handle can be freed in between; `tp_dm_cancel` only sets a flag.
    private func cancel(_ ticket: UInt64) {
        stateLock.lock()
        defer { stateLock.unlock() }
        guard tickets.cancel(ticket) == .interruptConnection, let handle = rawConnection else {
            return
        }
        tp_dm_cancel(handle)
    }

    // All parameter bytes sit in one buffer so every pointer handed to the bridge lives for the whole call.
    private static func withStatement<T>(
        _ statement: String,
        binds: [DamengBind],
        _ body: (UnsafeBufferPointer<UInt8>, UnsafeBufferPointer<TpDmParam>) -> T
    ) -> T {
        var storage: [UInt8] = []
        var layout: [(kind: Int32, offset: Int, length: Int)] = []
        for bind in binds {
            let payload: [UInt8]
            let kind: Int32
            switch bind {
            case .null:
                payload = []
                kind = Int32(TP_DM_PARAM_NULL)
            case .text(let text):
                payload = Array(text.utf8)
                kind = Int32(TP_DM_PARAM_TEXT)
            case .bytes(let data):
                payload = Array(data)
                kind = Int32(TP_DM_PARAM_BYTES)
            }
            layout.append((kind, storage.count, payload.count))
            storage.append(contentsOf: payload)
        }
        let sql = Array(statement.utf8)
        return sql.withUnsafeBufferPointer { sqlBytes in
            storage.withUnsafeBufferPointer { bytes in
                let params = layout.map { entry in
                    TpDmParam(
                        kind: entry.kind,
                        bytes: entry.length == 0 ? nil : bytes.baseAddress.map { $0 + entry.offset },
                        length: entry.length
                    )
                }
                return params.withUnsafeBufferPointer { body(sqlBytes, $0) }
            }
        }
    }

    fileprivate static func decode(_ result: OpaquePointer) throws -> DamengRawResult {
        let columnCount = tp_dm_result_column_count(result)
        let rowCount = tp_dm_result_row_count(result)
        let columns = try (0..<columnCount).map { index in
            try string(result: result, column: index, reader: tp_dm_result_column_name)
        }
        let columnTypeNames = try (0..<columnCount).map { index in
            try string(result: result, column: index, reader: tp_dm_result_column_type)
        }
        let rows = try (0..<rowCount).map { rowIndex in
            try (0..<columnCount).map { columnIndex in
                try cell(result: result, row: rowIndex, column: columnIndex)
            }
        }
        let outputLines = (0..<tp_dm_result_output_line_count(result)).compactMap { index -> String? in
            var length = 0
            guard let bytes = tp_dm_result_output_line(result, index, &length) else { return nil }
            return String(decoding: UnsafeBufferPointer(start: bytes, count: length), as: UTF8.self)
        }
        let affected = tp_dm_result_rows_affected(result)
        return DamengRawResult(
            columns: columns,
            columnTypeNames: columnTypeNames,
            rows: rows,
            rowsAffected: affected > UInt64(Int.max) ? Int.max : Int(affected),
            executionTime: tp_dm_result_execution_time(result),
            isTruncated: tp_dm_result_is_truncated(result),
            outputLines: outputLines,
            warningCode: tp_dm_result_warning_code(result)
        )
    }

    private static func string(
        result: OpaquePointer,
        column: Int,
        reader: (OpaquePointer?, Int, UnsafeMutablePointer<Int>?) -> UnsafePointer<UInt8>?
    ) throws -> String {
        var length = 0
        guard let bytes = reader(result, column, &length),
              let value = String(bytes: UnsafeBufferPointer(start: bytes, count: length), encoding: .utf8) else {
            throw DamengError(message: String(localized: "Dameng returned invalid UTF-8 metadata."))
        }
        return value
    }

    private static func cell(result: OpaquePointer, row: Int, column: Int) throws -> PluginCellValue {
        switch tp_dm_result_cell_kind(result, row, column) {
        case Int32(TP_DM_CELL_NULL):
            return .null
        case Int32(TP_DM_CELL_TEXT):
            let data = try cellData(result: result, row: row, column: column)
            guard let value = String(data: data, encoding: .utf8) else {
                throw DamengError(message: String(localized: "Dameng returned invalid UTF-8 text."))
            }
            return .text(value)
        case Int32(TP_DM_CELL_BYTES):
            return .bytes(try cellData(result: result, row: row, column: column))
        default:
            throw DamengError(message: String(localized: "Dameng returned an invalid result cell."))
        }
    }

    private static func cellData(result: OpaquePointer, row: Int, column: Int) throws -> Data {
        var length = 0
        guard let bytes = tp_dm_result_cell_bytes(result, row, column, &length) else {
            if length == 0 { return Data() }
            throw DamengError(message: String(localized: "Dameng returned an invalid result value."))
        }
        return Data(bytes: bytes, count: length)
    }

    // A statement the caller stopped surfaces as `DamengStatementCancelled`, which `run` reports as a cancelled query.
    // Everything else carries whether the connection survived, which decides whether the driver may reconnect.
    fileprivate static func failure(from pointer: OpaquePointer?) -> any Error {
        guard let pointer else {
            return DamengError(message: String(localized: "The Dameng operation failed."))
        }
        defer { tp_dm_error_free(pointer) }
        let closedConnection = tp_dm_error_is_connection_lost(pointer)
        if tp_dm_error_is_cancellation(pointer) {
            return DamengStatementCancelled(closedConnection: closedConnection)
        }
        var length = 0
        let detail = tp_dm_error_message(pointer, &length).flatMap {
            String(bytes: UnsafeBufferPointer(start: $0, count: length), encoding: .utf8)
        }
        if let refusal = DamengTLSSettings.refusalMessage(tp_dm_error_tls_refusal(pointer), detail: detail) {
            return DamengError(message: refusal)
        }
        return DamengError(
            message: detail ?? String(localized: "The Dameng operation failed."),
            closedConnection: closedConnection,
            serverCode: tp_dm_error_code(pointer),
            isTimeout: tp_dm_error_is_timeout(pointer)
        )
    }
}

// Lives on the connection's queue for one `tp_dm_stream` call: the bridge calls back on that thread only.
private final class DamengBatchSink: @unchecked Sendable {
    private let onBatch: @Sendable (DamengRawResult) -> Bool
    private(set) var failure: (any Error)?

    init(onBatch: @escaping @Sendable (DamengRawResult) -> Bool) {
        self.onBatch = onBatch
    }

    func receive(_ batch: OpaquePointer) -> Bool {
        do {
            return onBatch(try DamengConnection.decode(batch))
        } catch {
            failure = error
            return false
        }
    }
}

// A retired handle crosses to the queue that closes it; nothing else holds it by then.
private struct DamengHandle: @unchecked Sendable {
    let pointer: OpaquePointer
}
