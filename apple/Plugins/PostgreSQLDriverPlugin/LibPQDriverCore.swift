//
//  LibPQDriverCore.swift
//  PostgreSQLDriverPlugin
//
//  Shared libpq connection lifecycle and query execution for every
//  PostgreSQL-wire driver in this plugin (PostgreSQL, Redshift, CockroachDB).
//

import Foundation
import os
import TableProPluginKit
import TableProPostgreSQLCore

final class LibPQDriverCore: @unchecked Sendable {
    private let config: DriverConnectionConfig
    private let schemaFallbackQueries: [String]
    private let singleConnectionMode: Bool
    private let pinsCatalogSearchPath: Bool
    private let connectionLock = NSLock()
    private var _libpqConnection: LibPQPluginConnection?
    private var _lostConnection = false
    // Outlives each connection, so a Stop holds back a user statement whichever connection it waits for.
    let statementTickets = PluginStatementTickets()

    private var libpqConnection: LibPQPluginConnection? {
        connectionLock.withLock { _libpqConnection }
    }

    private struct SchemaState {
        var current = "public"
        var selected: String?
    }

    // Read by statement generation on any thread while a connect or a schema switch writes it.
    private let schemaState = OSAllocatedUnfairLock(initialState: SchemaState())

    var currentSchema: String { schemaState.withLock { $0.current } }
    private var selectedSchema: String? { schemaState.withLock { $0.selected } }

    // Where a connect lands: the schema the user chose on this core, which a reconnect sets again, else the one the
    // host asked to start in, which it names only when no startup command of the user's could move the path after it.
    private var schemaLanding: LibPQSchemaLanding? {
        if let selectedSchema { return .selected(selectedSchema) }
        guard let initial = config.additionalFields["initialSchema"], !initial.isEmpty else { return nil }
        return .initial(initial)
    }

    var onPostConnect: (@Sendable () async throws -> Void)?
    var connectPlan: LibPQConnectPlan?
    var directTLSMemory: LibPQDirectTLSMemory?

    // Guarded by `connectionLock`. Answers the connect's first flight already carries, for `onPostConnect` to read.
    private var connectAnswers: [String: Result<PluginQueryResult, Error>] = [:]
    // Guarded by `connectionLock`. Set by a connect whose first flight applied the host's timeout, spent by the host's
    // first `applyQueryTimeout`.
    private var connectAppliedTimeoutMilliseconds: Int?

    /// Set by `LibPQBackedDriver` for the span of one connect, so every driver built on this
    /// core reports its handshake steps without having to thread a parameter through its own
    /// `connect()` and duplicate the setup each one does around it.
    var stageReporter: ConnectionStageReporter?

    var serverVersion: String? { libpqConnection?.serverVersion() }
    /// Latched, because `disconnect()` drops the connection object that knew it and the app asks
    /// this question of the driver it is still holding: the pool closes a lost entry, and the
    /// before-use check pings one, both after something disconnected it.
    var hasLostConnection: Bool {
        connectionLock.withLock {
            if _libpqConnection?.hasLostConnection == true {
                _lostConnection = true
            }
            return _lostConnection
        }
    }
    var serverVersionNumber: Int32 { libpqConnection?.serverVersionNumber() ?? 0 }
    var serverVersionSetting: String? { libpqConnection?.serverVersionSetting() }
    var standardConformingStrings: Bool { libpqConnection?.standardConformingStrings ?? true }

    /// Whether a backslash escapes in a plain string literal on this session, which is exactly what
    /// `standard_conforming_strings` decides. The connection re-reads it from every `ParameterStatus` the server
    /// sends, so a `SET standard_conforming_strings` the user runs is reflected once it has run.
    var sessionLexicalState: PluginSessionLexicalState? {
        guard let connection = libpqConnection else { return nil }
        return PluginSessionLexicalState(
            determined: .backslashEscapesInSingleQuotes,
            enabled: connection.standardConformingStrings ? [] : .backslashEscapesInSingleQuotes
        )
    }

    // Redshift and CockroachDB pass false: CockroachDB drops a SET LOCAL sent outside an explicit transaction (v25.2),
    // and Redshift was never measured with one. Neither has user-defined operators, so their catalog SQL names
    // pg_catalog on every function call instead (apple/scripts/ci/check-postgresql-qualified-calls.py).
    init(
        config: DriverConnectionConfig,
        schemaFallbackQueries: [String] = PostgreSQLSchemaQueries.schemaFallbackQueries,
        singleConnectionMode: Bool = false,
        pinsCatalogSearchPath: Bool = true
    ) {
        self.config = config
        self.schemaFallbackQueries = schemaFallbackQueries
        self.singleConnectionMode = singleConnectionMode
        self.pinsCatalogSearchPath = pinsCatalogSearchPath
    }

    // MARK: - Connection

    func connect() async throws {
        let server = try Self.serverEndpoint(for: config)
        let timeout = LibPQConnectTimeout(additionalFields: config.additionalFields)
        let started = ContinuousClock.now
        let kerberos = try await LibPQKerberosSignIn.resolve(
            additionalFields: config.additionalFields,
            timeoutMilliseconds: timeout.milliseconds
        )
        let elapsedMilliseconds = Int(started.duration(to: .now) / .milliseconds(1))
        let pqConn = LibPQPluginConnection(
            host: server.host,
            port: server.port,
            user: config.username,
            password: config.password.isEmpty ? nil : config.password,
            database: config.database,
            sslConfig: config.ssl,
            options: config.additionalFields["connectionOptions"],
            applicationName: LibPQConnectionString.applicationName(
                forPurpose: config.additionalFields["connectionPurpose"]
            ),
            suppressServerSideCancel: singleConnectionMode,
            connectTimeout: LibPQConnectTimeout(milliseconds: timeout.milliseconds - elapsedMilliseconds),
            kerberos: kerberos,
            serverName: config.tunneledServerName,
            pinsCatalogSearchPath: pinsCatalogSearchPath,
            directTLS: directTLSMemory,
            statementTickets: statementTickets
        )
        connectionLock.withLock {
            connectAnswers = [:]
            connectAppliedTimeoutMilliseconds = nil
        }
        defer { connectionLock.withLock { connectAnswers = [:] } }

        do {
            try await withTaskCancellationHandler {
                try await pqConn.connect(reportingStage: stageReporter ?? { _ in })
                // Provisional only: bootstrap callers can reach the handle, but the connection does
                // not become usable until finishConnecting clears the absolute connect deadline.
                connectionLock.withLock {
                    _libpqConnection = pqConn
                    _lostConnection = false
                }

                let landing = schemaLanding
                let sessionSchema: PostgreSQLSchemaProbe
                var targetApplied = false
                if let connectPlan {
                    (sessionSchema, targetApplied) = await runConnectPlan(connectPlan, landing: landing, on: pqConn)
                } else {
                    sessionSchema = await probeSchema(pqConn, query: PostgreSQLSchemaQueries.currentSchema)
                }
                // A session that already starts in its initial schema keeps its path, which may name more schemas.
                let startsThere = landing?.startsIn(sessionSchema) == true
                if startsThere { targetApplied = true }
                switch sessionSchema {
                case .schema(let schema):
                    schemaState.withLock { $0.current = schema }
                case .empty where !targetApplied:
                    if let fallback = await firstFallbackSchema(pqConn) {
                        schemaState.withLock { $0.current = fallback }
                        _ = try? await pqConn.executeQuery(PostgreSQLSchemaQueries.setSearchPath(toSchema: fallback))
                    }
                case .empty, .failed:
                    break
                }

                if let landing {
                    if !targetApplied {
                        targetApplied = (try? await pqConn.executeQuery(
                            PostgreSQLSchemaQueries.setSearchPath(toSchema: landing.schema)
                        )) != nil
                    }
                    if targetApplied {
                        schemaState.withLock {
                            $0.current = landing.schema
                            // A path this connect set is the one a reconnect of this core sets again.
                            if !startsThere { $0.selected = landing.schema }
                        }
                    }
                }

                try await onPostConnect?()
                try await pqConn.finishConnecting()
                try Task.checkCancellation()
            } onCancel: {
                pqConn.cancelConnect()
            }
        } catch {
            connectionLock.withLock {
                if _libpqConnection === pqConn { _libpqConnection = nil }
            }
            pqConn.disconnect()
            throw error
        }
    }

    // The settings go last: a statement that fails rolls back every `SET` before it in the implicit transaction, and
    // the reads have answered by then. The schema rides in the same Query, so it costs no round trip of its own, and
    // works behind a pooler that refuses the startup `options` parameter. An initial schema goes right after the
    // schema read, before any read pins the path, so it can compare against the session's own current schema and
    // leave a path that already starts there alone. A schema the user chose is set as a `SET` would set it. Neither
    // fails on a schema that is not there. Answers whether the schema stands, which it does not when a read failed.
    private func runConnectPlan(
        _ plan: LibPQConnectPlan,
        landing: LibPQSchemaLanding?,
        on pqConn: LibPQPluginConnection
    ) async -> (probe: PostgreSQLSchemaProbe, schemaApplied: Bool) {
        var leading = [PostgreSQLSchemaQueries.currentSchema]
        var settings: [String] = []
        switch landing {
        case .initial(let schema):
            leading.append(PostgreSQLSchemaQueries.setSearchPathUnlessCurrent(toSchema: schema))
        case .selected(let schema):
            settings.append(PostgreSQLSchemaQueries.setSearchPath(toSchema: schema))
        case nil:
            break
        }
        if let milliseconds = plan.statementTimeoutMilliseconds {
            settings.append(LibPQConnectPlan.statementTimeout(milliseconds: milliseconds))
        }
        let scanSetting = plan.stabilizesBrowseScans
            ? LibPQConnectPlan.browseScanSetting(backendProcessID: pqConn.backendProcessID)
            : nil
        if let scanSetting { settings.append(scanSetting) }

        let batch = LibPQCatalogBatch(leading: leading, reads: plan.reads, trailing: settings)
        let startTime = Date()
        guard let answered = try? await pqConn.executeStatementBatch(batch.text) else { return (.failed, false) }
        let executionTime = Date().timeIntervalSince(startTime)

        var answers: [String: Result<PluginQueryResult, Error>] = [:]
        for (read, index) in zip(plan.reads, batch.readResultIndexes) where index < answered.count {
            answers[read.statement] = answered[index].map { Self.pluginResult($0, executionTime: executionTime) }
        }
        let committed = answered.count == batch.statementCount && answered.allSatisfy { (try? $0.get()) != nil }
        // Only a Query that ran to the end committed its settings: a later failure rolled the `SET` back.
        let schemaApplied = landing != nil && committed
        connectionLock.withLock {
            connectAnswers = answers
            connectAppliedTimeoutMilliseconds = committed ? plan.statementTimeoutMilliseconds : nil
        }

        if let scanSetting {
            await finishBrowseScanSetting(scanSetting, answered: answered, batch: batch, on: pqConn)
        }
        let schemaRows = answered.first.flatMap { try? $0.get().rows }
        return (PostgreSQLSchemaQueries.probe(rows: schemaRows), schemaApplied)
    }

    // A read that failed ended the Query before the setting, so it goes alone. One the server refused stays refused.
    private func finishBrowseScanSetting(
        _ statement: String,
        answered: [Result<LibPQPluginQueryResult, Error>],
        batch: LibPQCatalogBatch,
        on pqConn: LibPQPluginConnection
    ) async {
        let rows: [[PluginCellValue]]?
        if answered.count == batch.statementCount {
            rows = answered.last.flatMap { try? $0.get().rows }
        } else {
            rows = (try? await pqConn.executeQuery(statement))?.rows
        }
        guard rows?.isEmpty == false else { return }
        await pqConn.noteDirectBackend()
    }

    private func firstFallbackSchema(_ pqConn: LibPQPluginConnection) async -> String? {
        for query in schemaFallbackQueries {
            // The search-path read answers from the session's own path; a schema listing reads the catalogs.
            let readsCatalogs = query != PostgreSQLSchemaQueries.firstSearchPathSchema
            if case .schema(let schema) = await probeSchema(pqConn, query: query, readsCatalogs: readsCatalogs) {
                return schema
            }
        }
        return nil
    }

    private func probeSchema(
        _ pqConn: LibPQPluginConnection,
        query: String,
        readsCatalogs: Bool = false
    ) async -> PostgreSQLSchemaProbe {
        let result = readsCatalogs && pinsCatalogSearchPath
            ? try? await pqConn.executeTransactionScopedRead(PostgreSQLCatalogSearchPath.pinned + query)
            : try? await pqConn.executeQuery(query)
        return PostgreSQLSchemaQueries.probe(rows: result?.rows)
    }

    static func serverEndpoint(for config: DriverConnectionConfig) throws -> (host: String, port: Int) {
        guard let path = PostgreSQLLocalSocket.path(in: config.additionalFields) else {
            return (config.host, config.port)
        }
        let socket = PostgreSQLLocalSocket.endpoint(path: path, port: config.port)
        if let issue = PostgreSQLLocalSocket.issue(for: socket) {
            throw LibPQPluginError(message: issue.message, sqlState: nil, detail: nil)
        }
        return (socket.directory, socket.port)
    }

    func applySchema(_ schema: String) async throws {
        _ = try await execute(query: PostgreSQLSchemaQueries.setSearchPath(toSchema: schema))
        schemaState.withLock {
            $0.selected = schema
            $0.current = schema
        }
    }

    func disconnect() {
        let pqConn = connectionLock.withLock { () -> LibPQPluginConnection? in
            defer { _libpqConnection = nil }
            if _libpqConnection?.hasLostConnection == true {
                _lostConnection = true
            }
            return _libpqConnection
        }
        pqConn?.disconnect()
    }

    func ping() async throws {
        guard let pqConn = libpqConnection else {
            throw LibPQPluginError.notConnected
        }
        try await pqConn.ping()
    }

    // MARK: - Query Execution

    func execute(
        query: String,
        probesBeforeBlock: Bool = false,
        ticket: PluginStatementTickets.Ticket? = nil,
        isHostCleanup: Bool = false
    ) async throws -> PluginQueryResult {
        let pqConn = try connection()
        let startTime = Date()
        let result = try await pqConn.executeQuery(
            query, probesBeforeBlock: probesBeforeBlock, ticket: ticket, isHostCleanup: isHostCleanup
        )
        return PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.affectedRows,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: result.isTruncated
        )
    }

    func executeSingleStatement(
        query: String,
        probesBeforeBlock: Bool = false,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> PluginQueryResult {
        let pqConn = try connection()
        let startTime = Date()
        let result = try await pqConn.executeSingleStatement(
            query, probesBeforeBlock: probesBeforeBlock, ticket: ticket
        )
        return PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.affectedRows,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: result.isTruncated
        )
    }

    /// The one way a statement the driver or the host (`PluginStatementContext.readsCatalog`) writes against the
    /// catalogs runs. Under `PostgreSQLCatalogSearchPath`,
    /// whatever schema the session is pinned to, so a function or operator in that schema cannot stand in for a
    /// `pg_catalog` one. A definition that is replayed (table DDL, routines, triggers, types) reads pinned and comes
    /// back qualified, as `pg_dump` writes it. `namesRelativeTo` is for what a person reads or compares across
    /// schemas: the column spellings, index definitions, check constraints and partition bounds.
    func executeCatalogRead(_ statement: String, namesRelativeTo schema: String? = nil) async throws -> PluginQueryResult {
        guard pinsCatalogSearchPath else { return try await execute(query: statement) }
        let path = schema.map(PostgreSQLCatalogSearchPath.relative(to:)) ?? PostgreSQLCatalogSearchPath.pinned
        return try await executeTransactionScopedRead(path + statement)
    }

    func makeConnectPlan(reads: [PostgreSQLCatalogRead], stabilizesBrowseScans: Bool) -> LibPQConnectPlan {
        let options = config.additionalFields["connectionOptions"] ?? ""
        let namesScanSetting = LibPQConnectionString.settingNames(in: options).contains("synchronize_seqscans")
        return LibPQConnectPlan(
            reads: reads,
            statementTimeoutMilliseconds: config.additionalFields["queryTimeoutSeconds"]
                .flatMap { Int($0) }
                .map(PluginQueryTimeout.milliseconds),
            stabilizesBrowseScans: stabilizesBrowseScans && !namesScanSetting
        )
    }

    // The server runs one Query's statements as one implicit transaction, so one `SET LOCAL` covers every read up to
    // the next. A read the batch never reached is sent alone, unless the caller stops at the first failure anyway.
    func executeCatalogReads(
        _ reads: [PostgreSQLCatalogRead],
        stopsAtFirstFailure: Bool = false
    ) async -> [Result<PluginQueryResult, Error>] {
        let prefetched = connectionLock.withLock { connectAnswers }
        if !prefetched.isEmpty {
            var answers: [Result<PluginQueryResult, Error>] = []
            for read in reads {
                if let answer = prefetched[read.statement] {
                    answers.append(answer)
                } else {
                    answers.append(await catalogReadResult(read))
                }
            }
            return answers
        }
        guard pinsCatalogSearchPath, reads.count > 1, let pqConn = libpqConnection else {
            return await catalogReadsOneByOne(reads)
        }

        let batch = LibPQCatalogBatch(reads: reads)
        let startTime = Date()
        let answered: [Result<LibPQPluginQueryResult, Error>]
        do {
            guard let results = try await pqConn.executeStatementBatch(batch.text) else {
                return await catalogReadsOneByOne(reads)
            }
            answered = results
        } catch {
            return reads.map { _ in .failure(error) }
        }
        let executionTime = Date().timeIntervalSince(startTime)

        var answers: [Result<PluginQueryResult, Error>] = []
        for (read, index) in zip(reads, batch.readResultIndexes) {
            if index < answered.count {
                answers.append(answered[index].map { Self.pluginResult($0, executionTime: executionTime) })
            } else if stopsAtFirstFailure, let failed = answers.first(where: { (try? $0.get()) == nil }) {
                answers.append(failed)
            } else {
                answers.append(await catalogReadResult(read))
            }
        }
        return answers
    }

    private func catalogReadsOneByOne(_ reads: [PostgreSQLCatalogRead]) async -> [Result<PluginQueryResult, Error>] {
        var answers: [Result<PluginQueryResult, Error>] = []
        for read in reads {
            answers.append(await catalogReadResult(read))
        }
        return answers
    }

    private func catalogReadResult(_ read: PostgreSQLCatalogRead) async -> Result<PluginQueryResult, Error> {
        do {
            return .success(try await executeCatalogRead(read.statement, namesRelativeTo: read.namesRelativeTo))
        } catch {
            return .failure(error)
        }
    }

    private static func pluginResult(_ result: LibPQPluginQueryResult, executionTime: TimeInterval) -> PluginQueryResult {
        PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.affectedRows,
            executionTime: executionTime,
            isTruncated: result.isTruncated
        )
    }

    private func executeTransactionScopedRead(_ statement: String) async throws -> PluginQueryResult {
        let pqConn = try connection()
        let startTime = Date()
        let result = try await pqConn.executeTransactionScopedRead(statement)
        return PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.affectedRows,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: result.isTruncated
        )
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> PluginQueryResult {
        let pqConn = try connection()
        let startTime = Date()
        let result = try await pqConn.executeParameterizedQuery(query, parameters: parameters, ticket: ticket)
        return PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.affectedRows,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: result.isTruncated
        )
    }

    func executePipeline(
        _ statements: [LibPQPipelineStatement],
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> [PluginBatchStatementOutcome]? {
        try await connection().executePipeline(statements, ticket: ticket)
    }

    func executeReadOnly(
        query: String,
        parameters: [PluginCellValue]?,
        scope: LibPQReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> PluginQueryResult {
        let pqConn = try connection()
        let startTime = Date()
        let result = try await pqConn.executeReadOnlyStatement(
            query, parameters: parameters, scope: scope, ticket: ticket
        )
        return Self.answer(result, since: startTime)
    }

    func executeBoundedReadOnly(
        query: String,
        parameters: [PluginCellValue]?,
        bound: LibPQReadBound,
        scope: LibPQReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> PluginQueryResult {
        let pqConn = try connection()
        let startTime = Date()
        let result = try await pqConn.boundedReadOnlyStatement(
            query, parameters: parameters, bound: bound, scope: scope, ticket: ticket
        )
        return Self.answer(result, since: startTime)
    }

    // The statement an external caller approved, sent as `executeReadOnly`, `executeBoundedReadOnly`,
    // `executeParameterized` or `executeSingleStatement` sends it, with the relation column each result column reads.
    // Only a read-only read stops at `bound`: stopping a write would cancel what the caller approved to run to its end.
    // Any other keeps only the rows the bound needs.
    func executeExternalStatement(
        query: String,
        parameters: [PluginCellValue]?,
        readOnly: LibPQReadOnlyTransaction.Scope?,
        bound: LibPQReadBound?,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> PluginQueryResult {
        let pqConn = try connection()
        let startTime = Date()
        let keeping = bound.map { LibPQReadBound.keepLimit(rowCap: $0.rowCap) } ?? PluginRowLimits.emergencyMax
        let result: LibPQPluginQueryResult
        if let readOnly, let bound {
            result = try await pqConn.boundedReadOnlyStatement(
                query, parameters: parameters, bound: bound, scope: readOnly, ticket: ticket
            )
        } else if let readOnly {
            result = try await pqConn.executeReadOnlyStatement(
                query, parameters: parameters, scope: readOnly, ticket: ticket
            )
        } else if let parameters {
            result = try await pqConn.executeParameterizedQuery(
                query, parameters: parameters, keeping: keeping, ticket: ticket
            )
        } else {
            result = try await pqConn.executeSingleStatement(query, keeping: keeping, ticket: ticket)
        }
        var answer = Self.answer(result, since: startTime)
        answer.columnOrigins = await columnOrigins(for: result.columnSources)
        return answer
    }

    func copyFromStandardInput(
        statement: String,
        rows: PluginCopyData,
        readOnly: LibPQReadOnlyTransaction.Reason?,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> PluginQueryResult {
        let pqConn = try connection()
        let startTime = Date()
        let result = try await pqConn.copyFromStandardInput(statement, rows: rows, readOnly: readOnly, ticket: ticket)
        return Self.answer(result, since: startTime)
    }

    private static func answer(_ result: LibPQPluginQueryResult, since startTime: Date) -> PluginQueryResult {
        PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.affectedRows,
            timing: PluginQueryTiming(total: Date().timeIntervalSince(startTime), firstRow: result.firstRowTime),
            isTruncated: result.isTruncated
        )
    }

    // Unpinned (Redshift, CockroachDB) the lookup would run unscoped inside the user's transaction, so it reports none.
    private func columnOrigins(for sources: [PostgreSQLColumnOrigins.Source?]) async -> [PluginColumnOrigin?]? {
        guard pinsCatalogSearchPath else { return nil }
        guard let query = PostgreSQLColumnOrigins.lookupQuery(for: sources) else {
            return Array(repeating: nil, count: sources.count)
        }
        guard let lookup = try? await executeCatalogRead(query) else { return Array(repeating: nil, count: sources.count) }
        return PostgreSQLColumnOrigins.origins(for: sources, rows: lookup.rows)
    }

    func executeBoundedQuery(
        query: String,
        rowCap: Int,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> PluginQueryResult? {
        let pqConn = try connection()
        let startTime = Date()
        let result = try await pqConn.boundedQuery(query, rowCap: rowCap, ticket: ticket)
        return PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.affectedRows,
            timing: PluginQueryTiming(
                total: Date().timeIntervalSince(startTime),
                firstRow: result.firstRowTime
            ),
            isTruncated: result.isTruncated
        )
    }

    // Runs to its end and decodes only the rows the cap needs. A cancel at the cap would roll back what the statement
    // writes through a function, a view or `RETURNING`, so stopping at the source waits for a read the engine holds
    // read-only.
    func executeCappedUserQuery(
        query: String,
        rowCap: Int,
        parameters: [PluginCellValue]?,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> PluginQueryResult {
        let pqConn = try connection()
        let startTime = Date()
        let keeping = LibPQReadBound.keepLimit(rowCap: rowCap)
        let result: LibPQPluginQueryResult
        if let parameters {
            result = try await pqConn.executeParameterizedQuery(
                query, parameters: parameters, keeping: keeping, ticket: ticket
            )
        } else {
            result = try await pqConn.executeSingleStatement(
                query, keeping: keeping, probesBeforeBlock: true, ticket: ticket
            )
        }
        return Self.answer(result, since: startTime)
    }

    func streamRows(
        query: String,
        readOnly: LibPQReadOnlyTransaction.Scope? = nil
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let pqConn = libpqConnection else {
            return AsyncThrowingStream { $0.finish(throwing: LibPQPluginError.notConnected) }
        }
        return pqConn.streamQuery(query, readOnly: readOnly)
    }

    // The connection is read under the stop, and its server cancel opens a second connection, so it goes out after.
    func cancelQuery() {
        let stopping = statementTickets.stop { () -> LibPQPluginConnection? in
            guard let connection = libpqConnection, connection.stopRunningQuery() else { return nil }
            return connection
        }
        stopping?.requestServerCancelForStop()
    }

    func observeServerNotices(_ observer: (@Sendable (LibPQServerNotice) -> Void)?) {
        libpqConnection?.observeServerNotices(observer)
    }

    func fetchServerOutput() -> PluginServerOutput {
        guard let connection = libpqConnection else { return .none }
        return connection.takeServerOutput()
    }

    func nextNotifications(waitMicroseconds: Int64) async throws -> [LibPQNotification] {
        guard let connection = libpqConnection else { throw LibPQPluginError.notConnected }
        return try await connection.nextNotifications(waitMicroseconds: waitMicroseconds)
    }

    func cancelQueryKeepingReply() {
        libpqConnection?.requestServerCancelKeepingReply()
    }

    func interruptBlockedCallOnDisconnect() {
        libpqConnection?.interruptBlockedCallOnDisconnect()
    }

    func setPostgisOidMap(_ map: [UInt32: String]) {
        libpqConnection?.setPostgisOidMap(map)
    }

    func mergeCatalogTypeNames(_ names: [UInt32: String]) {
        libpqConnection?.mergeCatalogTypeNames(names)
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        let ms = PluginQueryTimeout.milliseconds(seconds)
        let alreadyApplied = connectionLock.withLock {
            defer { connectAppliedTimeoutMilliseconds = nil }
            return connectAppliedTimeoutMilliseconds == ms
        }
        guard !alreadyApplied else { return }
        _ = try await execute(query: LibPQConnectPlan.statementTimeout(milliseconds: ms))
    }

    func executeSessionSetting(
        _ statement: PostgreSQLBoundStatement,
        requiresIdleSession: Bool = false
    ) async throws -> [[PluginCellValue]] {
        try await connection().executeSessionSetting(
            statement.sql,
            parameters: statement.parameters,
            requiresIdleSession: requiresIdleSession
        ).rows
    }

    /// A connection that has gone away answers `.unknown` rather than `.idle`: a caller that reads
    /// "nothing open" opens a transaction of its own, and this is the one answer that must never be
    /// a guess.
    func sessionTransactionState() async -> PluginSessionTransactionState {
        guard let pqConn = libpqConnection else { return .unknown }
        return await pqConn.transactionState().sessionTransactionState
    }

    private func connection() throws -> LibPQPluginConnection {
        guard let pqConn = libpqConnection else {
            throw LibPQPluginError.notConnected
        }
        return pqConn
    }
}

// MARK: - Column-Batch Sink Reads

// The sink twins of the user-query reads (#4523): each writes cells straight into the column-batch sink and returns the
// shape and run without rows. The bounded read-only cursor read is not twinned; the driver runs it the frozen way.
extension LibPQDriverCore {
    func executeCappedUserQuery(
        query: String,
        rowCap: Int,
        parameters: [PluginCellValue]?,
        ticket: PluginStatementTickets.Ticket? = nil,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let pqConn = try connection()
        let startTime = Date()
        let keeping = max(rowCap, 1)
        let outcome: LibPQSinkedReadOutcome
        if let parameters {
            outcome = try await pqConn.executeParameterizedQuery(
                query, parameters: parameters, keeping: keeping, ticket: ticket, into: sink
            )
        } else {
            outcome = try await pqConn.executeSingleStatement(
                query, keeping: keeping, probesBeforeBlock: true, ticket: ticket, into: sink
            )
        }
        return Self.sinkedResult(outcome, since: startTime, columnOrigins: nil)
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        ticket: PluginStatementTickets.Ticket? = nil,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let pqConn = try connection()
        let startTime = Date()
        let outcome = try await pqConn.executeParameterizedQuery(query, parameters: parameters, ticket: ticket, into: sink)
        return Self.sinkedResult(outcome, since: startTime, columnOrigins: nil)
    }

    func executeSingleStatement(
        query: String,
        probesBeforeBlock: Bool = false,
        ticket: PluginStatementTickets.Ticket? = nil,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let pqConn = try connection()
        let startTime = Date()
        let outcome = try await pqConn.executeSingleStatement(
            query, probesBeforeBlock: probesBeforeBlock, ticket: ticket, into: sink
        )
        return Self.sinkedResult(outcome, since: startTime, columnOrigins: nil)
    }

    func executeReadOnly(
        query: String,
        parameters: [PluginCellValue]?,
        scope: LibPQReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket? = nil,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let pqConn = try connection()
        let startTime = Date()
        let outcome = try await pqConn.executeReadOnlyStatement(
            query, parameters: parameters, scope: scope, ticket: ticket, into: sink
        )
        return Self.sinkedResult(outcome, since: startTime, columnOrigins: nil)
    }

    // The relation column each result column reads, as `executeExternalStatement` resolves it. `readOnly` here is always
    // unbounded: a bounded read-only read is the cursor path the driver runs the frozen way.
    func executeExternalStatement(
        query: String,
        parameters: [PluginCellValue]?,
        readOnly: LibPQReadOnlyTransaction.Scope?,
        keeping: Int,
        ticket: PluginStatementTickets.Ticket? = nil,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let pqConn = try connection()
        let startTime = Date()
        let outcome: LibPQSinkedReadOutcome
        if let readOnly {
            outcome = try await pqConn.executeReadOnlyStatement(
                query, parameters: parameters, scope: readOnly, ticket: ticket, into: sink
            )
        } else if let parameters {
            outcome = try await pqConn.executeParameterizedQuery(
                query, parameters: parameters, keeping: keeping, ticket: ticket, into: sink
            )
        } else {
            outcome = try await pqConn.executeSingleStatement(query, keeping: keeping, ticket: ticket, into: sink)
        }
        return Self.sinkedResult(outcome, since: startTime, columnOrigins: await columnOrigins(for: outcome.columnSources))
    }

    private static func sinkedResult(
        _ outcome: LibPQSinkedReadOutcome,
        since startTime: Date,
        columnOrigins: [PluginColumnOrigin?]?
    ) -> PluginSinkedResult {
        PluginSinkedResult(
            columns: outcome.columns,
            columnTypeNames: outcome.columnTypeNames,
            rowsAffected: outcome.affectedRows,
            timing: PluginQueryTiming(total: Date().timeIntervalSince(startTime), firstRow: outcome.firstRowTime),
            isTruncated: outcome.isTruncated,
            columnMeta: nil,
            columnOrigins: columnOrigins
        )
    }
}

// MARK: - LibPQBackedDriver

// One turn of `executeStatements`: a stretch a pipeline answered, or one statement sent alone.
nonisolated enum LibPQBatchStep: Sendable {
    case pipelined([PluginBatchStatementOutcome])
    case alone(PluginBatchStatementOutcome)
}

protocol LibPQBackedDriver: PluginDatabaseDriver {
    var core: LibPQDriverCore { get }

    /// A requirement rather than an extension member alone, because the extension's own
    /// `fetchSchemaDetails` reads it: a protocol-extension property is statically dispatched, so a
    /// sibling class overriding it would never be asked.
    var supportsSchemaACLIntrospection: Bool { get }
}

extension LibPQBackedDriver {
    var sessionLexicalState: PluginSessionLexicalState? {
        core.sessionLexicalState
    }

    // Every libpq engine here reaches this through one conformance, so a sibling that does not declare the capability
    // (Redshift, whose COPY reads only its cloud sources) refuses here.
    func copyFromStandardInput(
        statement: String,
        rows: PluginCopyData,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        guard capabilities.contains(.copyFromStandardInput) else {
            throw PluginDriverUnsupportedOperation.copyFromStandardInput
        }
        let readOnly = LibPQReadOnlyTransaction.reason(for: context, capabilities: capabilities)
        return try await core.statementTickets.ticketed { ticket in
            try await core.copyFromStandardInput(statement: statement, rows: rows, readOnly: readOnly, ticket: ticket)
        }
    }

    /// The new name must be bare. Every libpq engine here rejects a qualified one, because this
    /// statement renames in place and never moves the object; `SET SCHEMA` is the separate verb.
    ///
    /// It lives on the protocol rather than on `PostgreSQLPluginDriver`, because Redshift and
    /// CockroachDB are siblings of that class rather than subclasses: an implementation there
    /// leaves both of them declaring the capability with nothing behind it.
    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws {
        let target = "\(quoteIdentifier(schema ?? core.currentSchema)).\(quoteIdentifier(name))"
        _ = try await execute(query: "ALTER \(objectType) \(target) RENAME TO \(quoteIdentifier(newName))")
    }

    /// Not the database the connection is on: PostgreSQL, Redshift and CockroachDB all answer that
    /// with a refusal, so the app keeps the item off a row it is browsing.
    func renameDatabase(name: String, to newName: String) async throws {
        _ = try await execute(
            query: "ALTER DATABASE \(quoteIdentifier(name)) RENAME TO \(quoteIdentifier(newName))"
        )
    }

    func renameSchema(name: String, to newName: String) async throws {
        _ = try await execute(
            query: "ALTER SCHEMA \(quoteIdentifier(name)) RENAME TO \(quoteIdentifier(newName))"
        )
    }

    func catalogRead(_ statement: String, namesRelativeTo schema: String? = nil) async throws -> PluginQueryResult {
        try await core.executeCatalogRead(statement, namesRelativeTo: schema)
    }

    func fetchCheckConstraints(table: String, schema: String?) async throws -> [PluginCheckConstraintInfo] {
        let resolvedSchema = schema ?? core.currentSchema
        let query = PostgreSQLSchemaQueries.checkConstraintsQuery(schema: resolvedSchema, table: table)
        let result = try await catalogRead(query, namesRelativeTo: resolvedSchema)
        return result.rows.compactMap { row in
            guard let name = row[safe: 0]?.asText,
                  let definition = row[safe: 1]?.asText else { return nil }
            return PluginCheckConstraintInfo(
                name: name,
                expression: PostgreSQLCheckConstraintDefinition.expression(fromConstraintDef: definition),
                columns: PostgreSQLTextArray.values(row[safe: 3]?.asText),
                isValidated: PostgreSQLCatalogBoolean.isTrue(row[safe: 2]?.asText)
            )
        }
    }

    func fetchRelationComment(table: String, schema: String) async throws -> String? {
        let query = PostgreSQLCommentStatements.relationCommentQuery(name: table, schema: schema)
        let result = try await catalogRead(query)
        return result.rows.first?.first?.asText?.nilIfEmpty
    }

    func connect() async throws {
        try await core.connect()
    }

    /// Routes back through `connect()` rather than calling the core directly, so a driver that
    /// overrides `connect()` to probe catalogs or remap errors still runs its own version.
    func connect(reportingStage report: @escaping ConnectionStageReporter) async throws {
        core.stageReporter = report
        defer { core.stageReporter = nil }
        try await connect()
    }

    func disconnect() {
        core.disconnect()
    }

    func ping() async throws {
        try await core.ping()
    }

    func execute(query: String) async throws -> PluginQueryResult {
        try await core.execute(query: query, probesBeforeBlock: true)
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await core.executeParameterized(query: query, parameters: parameters)
    }

    // The host sends a user's statements one at a time, so each goes through the extended query protocol.
    func executeUserQuery(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginQueryResult {
        try await core.statementTickets.ticketed { ticket in
            try await userQuery(query: query, rowCap: rowCap, parameters: parameters, ticket: ticket)
        }
    }

    private func userQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        ticket: PluginStatementTickets.Ticket
    ) async throws -> PluginQueryResult {
        if let cap = rowCap, cap > 0 {
            let read = try await core.executeCappedUserQuery(
                query: query, rowCap: cap, parameters: parameters, ticket: ticket
            )
            return Self.capped(read, rowCap: cap)
        }
        if let parameters {
            return try await core.executeParameterized(query: query, parameters: parameters, ticket: ticket)
        }
        return try await core.executeSingleStatement(query: query, probesBeforeBlock: true, ticket: ticket)
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await core.statementTickets.ticketed { ticket in
            let readOnly = readOnlyScope(context)
            if context.origin == .external {
                let answer = try await core.executeExternalStatement(
                    query: query,
                    parameters: parameters,
                    readOnly: readOnly,
                    bound: LibPQReadBound.ifSet(rowCap: rowCap, byteLimit: context.resultByteLimit),
                    ticket: ticket
                )
                return Self.capped(answer, rowCap: rowCap)
            }
            guard let readOnly else {
                return try await userQuery(query: query, rowCap: rowCap, parameters: parameters, ticket: ticket)
            }
            let answer = try await readOnlyRead(
                query: query, parameters: parameters, rowCap: rowCap, context: context, scope: readOnly, ticket: ticket
            )
            return Self.capped(answer, rowCap: rowCap)
        }
    }

    var providesColumnBatchSink: Bool { true }

    // The #4523 sink twin of `executeUserQuery(query:rowCap:parameters:context:)`: the same read, each cell written into
    // the store through `sink` instead of a `[[PluginCellValue]]`. The cap is applied at the source, so the row-mode
    // read stops decoding past it and sets `isTruncated` itself.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        guard !usesBoundedCursor(context, rowCap: rowCap) else {
            // The server cursor the bounded read-only read goes through is not twinned; run it the frozen way and replay.
            let frozen = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters, context: context)
            sink.append(result: frozen)
            return PluginSinkedResult(from: frozen)
        }
        return try await core.statementTickets.ticketed { ticket in
            let readOnly = readOnlyScope(context)
            if context.origin == .external {
                return try await core.executeExternalStatement(
                    query: query,
                    parameters: parameters,
                    readOnly: readOnly,
                    keeping: Self.sinkKeeping(rowCap: rowCap),
                    ticket: ticket,
                    into: sink
                )
            }
            guard let readOnly else {
                return try await userQuery(query: query, rowCap: rowCap, parameters: parameters, ticket: ticket, into: sink)
            }
            return try await core.executeReadOnly(
                query: query, parameters: parameters, scope: readOnly, ticket: ticket, into: sink
            )
        }
    }

    private func userQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        ticket: PluginStatementTickets.Ticket,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        if let cap = rowCap, cap > 0 {
            return try await core.executeCappedUserQuery(
                query: query, rowCap: cap, parameters: parameters, ticket: ticket, into: sink
            )
        }
        if let parameters {
            return try await core.executeParameterized(query: query, parameters: parameters, ticket: ticket, into: sink)
        }
        return try await core.executeSingleStatement(query: query, probesBeforeBlock: true, ticket: ticket, into: sink)
    }

    // A row cap or byte limit under read-only scope is served by a server cursor (`executeBoundedReadOnly`), which the
    // sink path does not twin.
    private func usesBoundedCursor(_ context: PluginStatementContext, rowCap: Int?) -> Bool {
        guard readOnlyScope(context) != nil else { return false }
        return LibPQReadBound.ifSet(rowCap: rowCap, byteLimit: context.resultByteLimit) != nil
    }

    private static func sinkKeeping(rowCap: Int?) -> Int {
        guard let rowCap, rowCap > 0 else { return PluginRowLimits.emergencyMax }
        return rowCap
    }

    // An app read the host marked `readOnly` alone, a catalog read among them, has no read-only reason and keeps its pin.
    // One that also sets `enforcesReadOnly` runs read-only and unpinned.
    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        if let readOnly = readOnlyScope(context) {
            guard context.isUserStatement else {
                return try await readOnlyRead(query: query, parameters: nil, rowCap: nil, context: context, scope: readOnly)
            }
            return try await core.statementTickets.ticketed { ticket in
                try await readOnlyRead(
                    query: query, parameters: nil, rowCap: nil, context: context, scope: readOnly, ticket: ticket
                )
            }
        }
        // The catalog entry runs its text as a multi-statement string, so it takes only the app's own SQL.
        if context.readsCatalog, context.origin == .app { return try await catalogRead(query) }
        // Host cleanup after a Stop comes here too, so only a statement the host marks as the user's takes a ticket, and
        // one it marks as its cleanup runs where no Stop reaches it.
        if context.isHostCleanup { return try await core.execute(query: query, probesBeforeBlock: true, isHostCleanup: true) }
        guard context.isUserStatement else { return try await execute(query: query) }
        return try await core.statementTickets.ticketed { ticket in
            try await core.execute(query: query, probesBeforeBlock: true, ticket: ticket)
        }
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await core.statementTickets.ticketed { ticket in
            guard let readOnly = readOnlyScope(context) else {
                return try await core.executeParameterized(query: query, parameters: parameters, ticket: ticket)
            }
            return try await readOnlyRead(
                query: query, parameters: parameters, rowCap: nil, context: context, scope: readOnly, ticket: ticket
            )
        }
    }

    // Each stretch a pipeline admits goes as one, every other statement alone, and the first failure ends the run. One
    // ticket covers the run from before its first wait, so a Stop at any point holds back every statement left.
    func executeStatements(_ statements: [PluginBatchStatement]) async throws -> [PluginBatchStatementOutcome]? {
        guard capabilities.contains(.statementBatches),
              statements.allSatisfy({ readOnlyScope($0.context) == nil && !$0.context.readsCatalog && $0.context.origin == .app })
        else { return nil }
        return try await core.statementTickets.ticketed { ticket in
            guard await sessionTransactionState() == .inTransaction else { return nil }
            var outcomes: [PluginBatchStatementOutcome] = []
            var index = 0
            while index < statements.count {
                // Read again each time: a statement sent alone may have changed how the session reads a literal.
                let admission = LibPQPipelineAdmission(session: sessionLexicalState)
                var end = index
                while end < statements.count, admission.admits(statements[end].query) { end += 1 }
                let stretch = end - index > 1
                    ? statements[index..<end].map { LibPQPipelineStatement(query: $0.query, parameters: $0.parameters ?? []) }
                    : nil
                let step: LibPQBatchStep
                do {
                    step = try await batchStep(stretch, alone: statements[index], ticket: ticket)
                } catch is PluginStatementTickets.HeldBack {
                    return outcomes + [.failed(CancellationError())]
                } catch {
                    return outcomes + [.failed(error)]
                }
                switch step {
                case .pipelined(let answered):
                    outcomes += answered
                    let failed = answered.contains { if case .failed = $0 { true } else { false } }
                    guard answered.count == stretch?.count, !failed else { return outcomes }
                    index = end
                case .alone(let outcome):
                    outcomes.append(outcome)
                    index += 1
                }
            }
            return outcomes
        }
    }

    // A pipeline the session declines leaves its first statement to go alone under the same ticket, so a Stop that
    // covered the attempt still holds it back.
    func batchStep(
        _ stretch: [LibPQPipelineStatement]?,
        alone statement: PluginBatchStatement,
        ticket: PluginStatementTickets.Ticket
    ) async throws -> LibPQBatchStep {
        if let stretch, let answered = try await core.executePipeline(stretch, ticket: ticket) {
            return .pipelined(answered)
        }
        let startedAt = Date()
        let result = if let parameters = statement.parameters {
            try await core.executeParameterized(query: statement.query, parameters: parameters, ticket: ticket)
        } else {
            try await core.execute(query: statement.query, probesBeforeBlock: true, ticket: ticket)
        }
        return .alone(.succeeded(rowsAffected: result.rowsAffected, executionTime: Date().timeIntervalSince(startedAt)))
    }

    private func readOnlyScope(_ context: PluginStatementContext) -> LibPQReadOnlyTransaction.Scope? {
        LibPQReadOnlyTransaction.scope(for: context, capabilities: capabilities)
    }

    // Bounded at the source when the caller set a row cap or a byte limit, whole otherwise.
    private func readOnlyRead(
        query: String,
        parameters: [PluginCellValue]?,
        rowCap: Int?,
        context: PluginStatementContext,
        scope: LibPQReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> PluginQueryResult {
        guard let bound = LibPQReadBound.ifSet(rowCap: rowCap, byteLimit: context.resultByteLimit) else {
            return try await core.executeReadOnly(query: query, parameters: parameters, scope: scope, ticket: ticket)
        }
        return try await core.executeBoundedReadOnly(
            query: query, parameters: parameters, bound: bound, scope: scope, ticket: ticket
        )
    }

    private static func capped(_ raw: PluginQueryResult, rowCap: Int?) -> PluginQueryResult {
        guard let cap = rowCap, cap > 0, raw.rows.count > cap else { return raw }
        var kept = PluginQueryResult(
            columns: raw.columns,
            columnTypeNames: raw.columnTypeNames,
            rows: Array(raw.rows.prefix(cap)),
            rowsAffected: raw.rowsAffected,
            executionTime: raw.executionTime,
            isTruncated: true
        )
        kept.columnOrigins = raw.columnOrigins
        return kept
    }

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        try await core.statementTickets.ticketed { ticket in
            try await core.executeBoundedQuery(query: query, rowCap: rowCap, ticket: ticket)
        }
    }

    // A context the read-only mode does not cover goes back to the host as PluginKit's default sends it, so Redshift,
    // which declares neither bit, never runs an `enforcesReadOnly` read without the mode.
    func executeBoundedQuery(
        query: String,
        rowCap: Int,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult? {
        guard let readOnly = readOnlyScope(context) else {
            guard !context.enforcesReadOnly, !context.readOnly, !context.readsCatalog,
                  context.allowsDestructive, context.allowsServerCode
            else { return nil }
            return try await executeBoundedQuery(query: query, rowCap: rowCap)
        }
        let bound = LibPQReadBound(rowCap: rowCap, byteLimit: context.resultByteLimit)
        return try await core.statementTickets.ticketed { ticket in
            guard context.origin == .app else {
                return try await core.executeExternalStatement(
                    query: query, parameters: nil, readOnly: readOnly, bound: bound, ticket: ticket
                )
            }
            return try await core.executeBoundedReadOnly(
                query: query, parameters: nil, bound: bound, scope: readOnly, ticket: ticket
            )
        }
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        core.streamRows(query: query)
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let readOnly = readOnlyScope(context) else { return streamRows(query: query) }
        return core.streamRows(query: query, readOnly: readOnly)
    }

    func cancelQuery() throws {
        core.cancelQuery()
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        try await core.applyQueryTimeout(seconds)
    }

    func sessionTransactionState() async -> PluginSessionTransactionState {
        await core.sessionTransactionState()
    }

    func fetchServerOutput() async throws -> PluginServerOutput {
        core.fetchServerOutput()
    }

    func switchSchema(to schema: String) async throws {
        try await core.applySchema(schema)
    }

    var currentSchema: String? { core.currentSchema }
    var supportsSchemas: Bool { true }
    var supportsTransactions: Bool { true }

    func beginTransaction() async throws {
        try await beginTransaction(mode: .serverDefault)
    }

    // Manual Commit and an agent's guard open the user's block here, and capped reads inside it need the probe's answer.
    func beginTransaction(mode: PluginTransactionAccessMode) async throws {
        _ = try await core.execute(query: postgresBeginTransactionStatement(mode: mode), probesBeforeBlock: true)
    }

    // The host ends the transaction a Stop left open through these, so no Stop reaches them.
    func commitTransaction() async throws {
        _ = try await core.execute(query: "COMMIT", isHostCleanup: true)
    }

    func rollbackTransaction() async throws {
        _ = try await core.execute(query: "ROLLBACK", isHostCleanup: true)
    }

    var serverVersion: String? { core.serverVersion }
    var hasLostConnection: Bool { core.hasLostConnection }
    var parameterStyle: ParameterStyle { .dollar }

    /// The PluginKit requirement, whose contract is inner text: the app and the export plugins wrap
    /// the result in their own quotes. Nothing in this plugin may build catalog SQL with it, because
    /// its correctness rests on `standard_conforming_strings` still being what the last connection
    /// message reported. `PostgreSQLObjectQueries.quoteLiteral` needs no such agreement, so every
    /// statement this plugin builds goes through that instead.
    func escapeStringLiteral(_ value: String) -> String {
        LibPQStringConformance.escape(value, standardConformingStrings: core.standardConformingStrings)
    }
}

// Which schema a connect lands on, and how it is set there.
nonisolated enum LibPQSchemaLanding: Equatable, Sendable {
    case selected(String)
    case initial(String)

    var schema: String {
        switch self {
        case .selected(let schema), .initial(let schema): return schema
        }
    }

    func startsIn(_ probe: PostgreSQLSchemaProbe) -> Bool {
        guard case .initial(let schema) = self, case .schema(let current) = probe else { return false }
        return current.utf8.elementsEqual(schema.utf8)
    }
}
