import Foundation
import TableProDatabase
import TableProModels
import TableProPluginKit
import TableProQuery

// The release an Oracle login reported, nil before one: 11g has no row limiting clause, so SQLBuilder spells a row
// limit for it.
nonisolated protocol OracleReleaseReporting: DatabaseDriver {
    var oracleServerRelease: OracleServerRelease? { get }
}

// A driver that refuses the app's own statements once the session has left the container its objects were listed in, and
// runs a file's anyway.
nonisolated protocol FileStatementRunning: DatabaseDriver {
    func executeFileStatement(_ statement: String) async throws
}

// Oracle on the shared core. The driver writes rows of its own, but edits here stay on SQLBuilder's Oracle SQL.
nonisolated final class OracleBackedDriver: PluginBackedDriver, OracleReleaseReporting, FileStatementRunning,
    @unchecked Sendable {
    private let oracle: OracleEngineDriver

    var oracleServerRelease: OracleServerRelease? {
        oracle.serverRelease
    }

    init(oracle: OracleEngineDriver, dialedHosts: [String], queryTimeoutSeconds: Int? = nil) {
        self.oracle = oracle
        super.init(
            plugin: oracle,
            dialedHosts: dialedHosts,
            queryTimeoutSeconds: queryTimeoutSeconds,
            readsOnly: { !SQLWriteClassifier.isWriteQuery($0, databaseType: .oracle) }
        )
    }

    // This device keeps no CA file for Oracle, so Verify CA is pointed at Verify Identity, which needs none.
    override func connect() async throws {
        do {
            try await super.connect()
        } catch let error as OracleEngineError where error.failure == .certificateAuthorityRequired {
            throw DatabaseError(message: DriverSSLConfiguration.oracleVerifyCaUnavailableMessage)
        }
    }

    override func cancelCurrentQuery() async throws {
        try oracle.cancelQuery()
    }

    func executeFileStatement(_ statement: String) async throws {
        var context = statementContext(statement)
        context.allowsServerCode = false
        let fileContext = context
        _ = try await exclusively { try await oracle.execute(query: statement, context: fileContext) }
    }

    // A read takes each row as the plugin reads it and cuts its values for display at once, so no row past the one in
    // hand is held whole. A write runs whole and reports the rows it changed.
    override func stream(
        query: String,
        options: StreamOptions,
        bindsToSession: Bool
    ) -> AsyncThrowingStream<StreamElement, Error> {
        guard !SQLWriteClassifier.isWriteQuery(query, databaseType: .oracle) else {
            return super.stream(query: query, options: options, bindsToSession: bindsToSession)
        }
        // One row past the cap, so the read says it stopped there.
        let rowBudget = options.maxRows == .max ? nil : options.maxRows + 1
        let oracle = oracle
        return Self.gridRows(options: options) { oracle.streamEachRow(query: query, rowBudget: rowBudget) }
    }

    // The rows are opened inside the read's task and let go when it returns, which ends the plugin's read at the cap.
    static func gridRows(
        options: StreamOptions,
        reading open: @escaping @Sendable () -> AsyncThrowingStream<PluginStreamElement, Error>
    ) -> AsyncThrowingStream<StreamElement, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    try await emitRows(open(), options: options, into: continuation)
                    if Task.isCancelled {
                        continuation.yield(.truncated(reason: .cancelled))
                    }
                    continuation.finish()
                } catch {
                    // Stop ends the read, so its error is the Stop itself.
                    if error is CancellationError || Task.isCancelled {
                        continuation.yield(.truncated(reason: .cancelled))
                        continuation.finish()
                    } else {
                        continuation.finish(throwing: error)
                    }
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    // Returns when the rows end or one past the cap arrived.
    private static func emitRows(
        _ rows: AsyncThrowingStream<PluginStreamElement, Error>,
        options: StreamOptions,
        into continuation: AsyncThrowingStream<StreamElement, Error>.Continuation
    ) async throws {
        var emitter = PluginRowEmitter(options: options)
        for try await element in rows {
            switch element {
            case .header(let header):
                emitter.begin(columns: header.columns, typeNames: header.columnTypeNames, into: continuation)
            case .rows(let batch):
                for row in batch {
                    guard emitter.emit(row, locator: nil, into: continuation) else { return }
                }
            }
        }
    }

    // MARK: - Transfer

    // Each object is listed under its owner (D14).
    override func makeExportCatalog(context: MobileTransferContext) async throws -> any MobileExportCatalog {
        OracleMobileExportCatalog(
            driver: oracle,
            script: ExportCatalogScript(databaseTypeId: DatabaseType.oracle.rawValue, session: settledLexicalFacts)
        )
    }

    override func makeWriteDialect(context: MobileTransferContext) async throws -> any MobileWriteDialect {
        OracleMobileWriteDialect(
            databaseTypeId: DatabaseType.oracle.rawValue,
            driver: oracle
        )
    }
}
