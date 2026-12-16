//
//  MongoDBPluginDriver.swift
//  TablePro
//

import Foundation
import os
import TableProLogRedaction
import TableProPluginKit

nonisolated final class MongoDBPluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    private let config: DriverConnectionConfig
    private let connectionLock = NSLock()
    private var _mongoConnection: MongoDBConnection?
    // The main thread reads the server identity through it while a connect or disconnect swaps it.
    private(set) var mongoConnection: MongoDBConnection? {
        get { connectionLock.withLock { _mongoConnection } }
        set { connectionLock.withLock { _mongoConnection = newValue } }
    }
    private var scriptRuntime: MongoScriptRuntime?
    private let statementTickets = PluginStatementTickets()
    private(set) var currentDb: String {
        didSet { reportedDatabaseLock.withLock { reportedDatabase = currentDb } }
    }
    // The main thread reads it while a statement or a switch moves `currentDb`.
    private let reportedDatabaseLock = NSLock()
    private var reportedDatabase: String
    private let columnKindLock = NSLock()
    private let rawFilterNormalizer = MongoDBRawFilterNormalizer()
    private var columnKindsByCollection: [String: [String: BsonValueKind]] = [:]
    // What filters are typed by: top-level fields and nested paths. Kept apart from the kinds writes are typed by, since
    // a filtered page leaves the fields it filtered on alone here and must still type the next write by what it read.
    private var filterKindsByCollection: [String: [String: BsonValueKind]] = [:]
    private var declaredSchemasByCollection: [String: MongoDBCollectionSchema] = [:]
    private var identityKindsByCollection: [String: Set<BsonValueKind>] = [:]
    private var binarySubtypesByCollection: [String: MongoDBBinarySubtypes] = [:]
    private var fieldKindsByCollection: [String: MongoDBFieldKinds] = [:]
    private let numberKinds = MongoDBNumberKindStore()

    private static let logger = Logger(subsystem: "com.TablePro", category: "MongoDBPluginDriver")

    var serverVersion: String? { mongoConnection?.serverVersion() }
    // The cached buildInfo only: `serverVersion` asks the server again when the connect could not read it.
    var serverIdentity: PluginServerIdentity? {
        guard let connection = mongoConnection else { return nil }
        return PluginServerIdentity(product: "MongoDB", version: connection.knownServerVersion)
    }
    var currentSchema: String? { nil }
    var supportsTransactions: Bool { false }
    func beginTransaction() async throws {}
    func commitTransaction() async throws {}
    func rollbackTransaction() async throws {}
    func quoteIdentifier(_ name: String) -> String { name }

    var capabilities: PluginCapabilities {
        [.cancelQuery, .statementPolicy, .columnDefaultMarks]
    }

    func defaultExportQuery(table: String) -> String? {
        MongoDBQueryBuilder().buildExportQuery(collection: table)
    }

    init(config: DriverConnectionConfig) {
        self.config = config
        self.currentDb = config.database
        self.reportedDatabase = config.database
        self.uuidRepresentation = MongoDBUuidRepresentation.resolve(
            config.additionalFields["mongoUuidRepresentation"]
        )
    }

    private let uuidRepresentation: MongoDBUuidRepresentation

    private static let systemDatabases: Set<String> = ["admin", "local", "config"]

    // MARK: - Connection Management

    func connect() async throws {
        // Auto-enable SRV for Atlas hostnames (*.mongodb.net) even if the toggle wasn't set,
        // since Atlas clusters only resolve via SRV records.
        let useSrv = config.additionalFields["mongoUseSrv"] == "true"
            || config.host.hasSuffix(".mongodb.net")
        let authMechanism = config.additionalFields["mongoAuthMechanism"]
        let replicaSet = config.additionalFields["mongoReplicaSet"]

        var extraParams: [String: String] = [:]
        for (key, value) in config.additionalFields where key.hasPrefix("mongoParam_") {
            let paramName = String(key.dropFirst("mongoParam_".count))
            if !paramName.isEmpty {
                extraParams[paramName] = value
            }
        }
        MongoDBConnectionURI.applySecrets(
            to: &extraParams,
            keyPassphrase: config.ssl.isEnabled && !config.ssl.clientCertificatePath.isEmpty
                ? config.additionalFields["sslClientKeyPassphrase"] : nil,
            sessionToken: authMechanism?.uppercased() == "MONGODB-AWS"
                ? config.additionalFields["mongoAWSSessionToken"] : nil
        )

        let effectiveHost = config.additionalFields["mongoHosts"].flatMap { hosts in
            hosts.isEmpty ? nil : hosts
        } ?? config.host
        // mongodb+srv URIs require TLS per the spec; force it on if the user left it Disabled.
        let effectiveSSL: SSLConfiguration = (useSrv && config.ssl.mode == .disabled)
            ? SSLConfiguration(mode: .required)
            : config.ssl
        let conn = MongoDBConnection(
            host: effectiveHost,
            port: config.port,
            user: config.username,
            password: config.password,
            database: currentDb,
            configuredDatabase: config.database,
            ssl: effectiveSSL,
            tunneledServerName: config.tunneledServerName,
            authSource: config.additionalFields["mongoAuthSource"],
            readPreference: config.additionalFields["mongoReadPreference"],
            writeConcern: config.additionalFields["mongoWriteConcern"],
            useSrv: useSrv,
            authMechanism: authMechanism,
            replicaSet: replicaSet,
            extraUriParams: extraParams,
            uuidRepresentation: uuidRepresentation,
            connectTimeout: MongoDBConnectTimeout(additionalFields: config.additionalFields)
        )

        try await conn.connect()

        if currentDb.isEmpty {
            do {
                let dbs = try await conn.listDatabases()
                currentDb = dbs.first { !Self.systemDatabases.contains($0) } ?? dbs.first ?? ""
            } catch {
                Self.logger.warning("listDatabases failed during connect, continuing without default database: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
            }
        }

        mongoConnection = conn
        scriptRuntime = MongoScriptRuntime(connection: conn)
    }

    /// Reports a server that has gone away, instead of the PluginKit default routing through
    /// `execute`.
    ///
    /// `MongoDBConnection.ping()` answers with a Bool, and the "select 1" arm of `execute` threw
    /// that answer away and returned a fabricated `ok = 1` row. So a paused Atlas cluster, a
    /// replica-set failover or a dropped network read as healthy for as long as the app ran: the
    /// health monitor never entered its reconnect and `ConnectionSession.liveness` stayed `.live`,
    /// which is what `ensureConnected` returns early on.
    func ping() async throws {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }
        guard try await conn.ping() else {
            throw MongoDBPluginError.notConnected
        }
    }

    func disconnect() {
        scriptRuntime?.reset()
        scriptRuntime = nil
        mongoConnection?.disconnect()
        mongoConnection = nil
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        mongoConnection?.setQueryTimeout(seconds)
    }

    // MARK: - Query Execution

    func execute(query: String) async throws -> PluginQueryResult {
        try await execute(query: query, context: PluginStatementContext())
    }

    // Host cleanup after a Stop comes here too, so only a statement the host marks as the user's takes a ticket.
    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        guard context.isUserStatement else { return try await run(query, context: context, ticket: nil) }
        return try await statementTickets.ticketed { try await run(query, context: context, ticket: $0) }
    }

    private func run(
        _ query: String,
        context: PluginStatementContext,
        ticket: PluginStatementTickets.Ticket?
    ) async throws -> PluginQueryResult {
        let startTime = Date()

        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)

        /// `ping()` above is what the health monitor calls now. This arm remains for a user who
        /// types `SELECT 1` into a MongoDB tab, and it reports the real answer rather than a row
        /// saying the server replied when it did not.
        if trimmed.lowercased() == "select 1" {
            guard try await conn.ping() else {
                throw MongoDBPluginError.notConnected
            }
            return PluginQueryResult(
                columns: ["ok"],
                columnTypeNames: ["Int32"],
                rows: [["1"]],
                rowsAffected: 0,
                executionTime: Date().timeIntervalSince(startTime)
            )
        }

        return try await runScript(trimmed, rowCap: nil, context: context, startTime: startTime, ticket: ticket)
    }

    // The user's statements take a ticket. `execute(query:)` takes none: host cleanup after a Stop goes through it.
    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await statementTickets.ticketed { try await run(query, context: PluginStatementContext(), ticket: $0) }
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await statementTickets.ticketed { try await run(query, context: context, ticket: $0) }
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?
    ) async throws -> PluginQueryResult {
        try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters, context: PluginStatementContext())
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        let startTime = Date()

        guard mongoConnection != nil else {
            throw MongoDBPluginError.notConnected
        }

        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        // A ping answers it, which changes nothing a Stop has to hold back.
        guard trimmed.lowercased() != "select 1" else {
            return try await execute(query: query, context: context)
        }
        return try await statementTickets.ticketed { ticket in
            try await runScript(trimmed, rowCap: rowCap, context: context, startTime: startTime, ticket: ticket)
        }
    }

    /// Runs one statement of the connection's shell and turns what it evaluated to into a result.
    private func runScript(
        _ statement: String,
        rowCap: Int?,
        context: PluginStatementContext,
        startTime: Date,
        ticket: PluginStatementTickets.Ticket?
    ) async throws -> PluginQueryResult {
        guard let runtime = scriptRuntime else { throw MongoDBPluginError.notConnected }

        let ceiling = MongoDBFindLimitPolicy.fetchLimit(parsedLimit: nil, rowCap: rowCap)
        do {
            let shell = MongoReadTrace.signposter.beginInterval("Shell")
            let outcome: MongoScriptStatementResult
            do {
                defer { MongoReadTrace.signposter.endInterval("Shell", shell) }
                outcome = try await runtime.evaluate(
                    statement: MongoShellCommandLine.rewrite(statement),
                    database: currentDb,
                    valueCeiling: ceiling,
                    access: MongoScriptAccess(context),
                    shell: MongoScriptRuntime.Shell(context),
                    admit: { [statementTickets] in try statementTickets.admit(ticket) {} }
                )
            }
            if let switched = outcome.databaseSwitch { currentDb = switched }
            let declared = try await declaredColumns(for: outcome)
            return capToRowCap(
                MongoScriptResultBuilder.result(
                    for: outcome,
                    startTime: startTime,
                    emptyColumns: MongoDBCollectionShape.emptyCollectionColumns(declaring: declared).map {
                        (name: $0, typeName: declaredTypeName(of: $0, in: declared))
                    },
                    documents: { documents, collection, isTruncated in
                        self.buildPluginResult(
                            from: documents, startTime: startTime,
                            isTruncated: isTruncated, collection: collection,
                            declared: declared,
                            recordsKinds: outcome.returnsStoredDocuments(in: self.currentDb),
                            filteredFields: outcome.find?.filteredFields ?? []
                        )
                    }
                ),
                rowCap: rowCap
            )
        } catch {
            throw reportedError(error)
        }
    }

    /// The fields the collection declares, for a find that returned whole documents; empty, and not
    /// read at all, for a projection, a pipeline or anything else. Read on the session driver because that is the one
    /// whose writer and filters use it: `fetchColumns` runs on a pooled driver whose caches this
    /// one never sees. Read again on a first page, so a refresh picks up a changed validator, and
    /// reused while paging.
    private func declaredColumns(for outcome: MongoScriptStatementResult) async throws -> MongoDBCollectionSchema {
        guard outcome.producedDocuments, outcome.returnsStoredDocuments(in: currentDb), let find = outcome.find,
              let collection = outcome.collection, !collection.isEmpty,
              let conn = mongoConnection else {
            return .empty
        }
        let key = columnKindKey(collection)
        let cached = columnKindLock.withLock { declaredSchemasByCollection[key] }
        let schema: MongoDBCollectionSchema
        if find.skip > 0, let cached {
            schema = cached
        } else {
            schema = try await declaredSchema(of: collection, conn: conn)
            columnKindLock.withLock { declaredSchemasByCollection[key] = schema }
        }
        return schema
    }

    private func declaredTypeName(of column: String, in schema: MongoDBCollectionSchema) -> String {
        schema.field(named: column)?.columnTypeName(representation: uuidRepresentation)
            ?? BsonDocumentFlattener.typeName(for: .objectId, representation: uuidRepresentation)
    }

    private func capToRowCap(_ result: PluginQueryResult, rowCap: Int?) -> PluginQueryResult {
        guard let rowCap, MongoDBFindLimitPolicy.isTruncated(rowCount: result.rows.count, rowCap: rowCap) else {
            return result
        }
        return result.capped(to: rowCap)
    }

    /// The error a failed statement surfaces, built in one place so the timeout wording and the
    /// note about documents already written cannot overwrite each other.
    ///
    /// A cancel stays a cancel even when the statement had written: the app discards the result of
    /// a query the user stopped, so there is nothing to show the note on. A write's failure leaves
    /// as a `MongoDBError` like every other, so the app reads its code the same way.
    private func reportedError(_ error: Error) -> Error {
        var underlying = error
        var writes = MongoWriteLedger()
        if let failure = error as? MongoScriptStatementFailure {
            if let switched = failure.databaseSwitch { currentDb = switched }
            underlying = failure.underlying
            writes = failure.writes
        }
        if underlying is CancellationError { return underlying }
        let failedWrite = underlying as? MongoWriteFailure
        let code = failedWrite?.code ?? (underlying as? MongoDBError)?.code ?? 0
        let message = failedWrite?.message ?? (underlying as? MongoDBError)?.message ?? underlying.localizedDescription
        let reported = writes.reportedMessage(
            code: code,
            message: message,
            failedWrite: failedWrite?.stage,
            maxTimeMS: mongoConnection?.effectiveMaxTimeMS(background: false)
        )
        guard reported != message || failedWrite != nil else { return underlying }
        return MongoDBError(code: code, message: reported)
    }

    // MARK: - Query Cancellation

    func cancelQuery() throws {
        statementTickets.stop { scriptRuntime?.cancel() }
    }

    // MARK: - Schema Operations

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        let entries = try await conn.listNamespaces(database: currentDb, named: nil)
            .compactMap(MongoDBNamespaceEntry.init(json:))
        return entries.sorted(by: { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending })
            .map { PluginTableInfo(name: $0.name, type: $0.pluginTableType, rowCount: nil) }
    }


    func sampleFieldPaths(table: String, schema: String?, limit: Int) async throws -> [PluginFieldPath] {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        let docs = try await conn.find(
            database: currentDb, collection: table,
            filter: "{}", sort: nil, projection: nil, skip: 0, limit: max(1, limit)
        ).docs

        return BsonDocumentFlattener.fieldPaths(from: docs, representation: uuidRepresentation)
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        let docs = try await conn.find(
            database: currentDb, collection: table,
            filter: "{}", sort: nil, projection: nil, skip: 0, limit: MongoStreamProjection.sampleSize
        ).docs

        let schema = try await declaredSchema(of: table, conn: conn)

        if docs.isEmpty {
            return MongoDBCollectionShape.emptyCollectionColumns(declaring: schema)
                .map { declaredColumnInfo($0, schema: schema) }
        }

        let sampled = BsonDocumentFlattener.unionColumns(from: docs)
        let kinds = BsonDocumentFlattener.columnKinds(
            for: sampled, documents: docs, representation: uuidRepresentation
        )
        rememberColumnKinds(kinds, for: sampled, collection: table)
        rememberFilterKinds(from: docs, columns: sampled, kinds: kinds, collection: table)

        let sampledColumns = sampled.enumerated().map { index, name in
            PluginColumnInfo(
                name: name,
                dataType: BsonDocumentFlattener.typeName(for: kinds[index], representation: uuidRepresentation),
                isNullable: name != MongoDBCollectionDDL.idField && schema.admitsNull(fieldNamed: name),
                isPrimaryKey: name == MongoDBCollectionDDL.idField,
                defaultValue: nil, extra: nil, charset: nil, collation: nil, comment: nil,
                allowedValues: schema.allowedValues[name]
            )
        }
        let unseen = MongoDBCollectionShape.declaredColumnsMissing(from: sampled, schema: schema)
        return sampledColumns + unseen.map { declaredColumnInfo($0, schema: schema) }
    }

    private func declaredColumnInfo(_ name: String, schema: MongoDBCollectionSchema) -> PluginColumnInfo {
        let field = schema.field(named: name)
        let isKey = name == MongoDBCollectionDDL.idField
        return PluginColumnInfo(
            name: name,
            dataType: field?.columnTypeName(representation: uuidRepresentation)
                ?? BsonDocumentFlattener.typeName(for: .objectId, representation: uuidRepresentation),
            isNullable: !isKey && schema.admitsNull(fieldNamed: name),
            isPrimaryKey: isKey,
            defaultValue: nil, extra: nil, charset: nil, collation: nil, comment: nil,
            allowedValues: schema.allowedValues[name]
        )
    }

    /// A user whose role can `find` but not `listCollections` still browses, with no declared
    /// fields, so a failed read is an empty schema rather than an error. A Stop is not a failure:
    /// swallowing it returned the page as though nothing had been cancelled.
    private func declaredSchema(of collection: String, conn: MongoDBConnection) async throws -> MongoDBCollectionSchema {
        do {
            let reply = try await conn.runCommandJson(
                MongoDBCollectionSchema.listCollectionsCommand(for: collection), database: currentDb
            )
            return MongoDBCollectionSchema.parse(listCollectionsReply: reply)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            return .empty
        }
    }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        guard mongoConnection != nil else {
            throw MongoDBPluginError.notConnected
        }

        let tables = try await fetchTables(schema: schema)
        try PluginNameSpellings.requireDistinctSpellings(tables.map(\.name))
        let concurrencyLimit = 4
        var result: [String: [PluginColumnInfo]] = [:]

        for batchStart in stride(from: 0, to: tables.count, by: concurrencyLimit) {
            let batchEnd = min(batchStart + concurrencyLimit, tables.count)
            let batch = tables[batchStart..<batchEnd]

            let batchResult = try await withThrowingTaskGroup(of: (String, [PluginColumnInfo])?.self) { group in
                for table in batch {
                    group.addTask {
                        do {
                            let columns = try await self.fetchColumns(table: table.name, schema: schema)
                            return (table.name, columns)
                        } catch {
                            Self.logger.debug("Skipping columns for \(table.name): \(error.localizedDescription)")
                            return nil
                        }
                    }
                }
                var pairs: [(String, [PluginColumnInfo])] = []
                for try await pair in group {
                    if let pair { pairs.append(pair) }
                }
                return pairs
            }

            for (name, columns) in batchResult {
                result[name] = columns
            }
        }

        return result
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        return try await indexEntries(of: table, in: currentDb, conn: conn).map(\.pluginIndexInfo)
    }

    /// A view has no indexes, and the server says so by refusing `listIndexes` with
    /// CommandNotSupportedOnView. libmongoc answers a missing collection the same way, with an
    /// empty list, which is what the Enumerate Indexes spec asks for.
    private func indexEntries(
        of collection: String,
        in database: String,
        conn: MongoDBConnection
    ) async throws -> [MongoDBIndexEntry] {
        do {
            return try await conn.listIndexes(database: database, collection: collection)
                .compactMap(MongoDBIndexEntry.init(json:))
        } catch let error as MongoDBError where error.code == MongoDBServerErrorCode.commandNotSupportedOnView {
            return []
        }
    }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        []
    }

    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        let count = try await conn.estimatedDocumentCount(
            database: currentDb, collection: table, background: true
        )
        return Int(count)
    }

    func fetchFilteredRowCount(
        table: String,
        queryFilters: [PluginQueryFilter],
        logicMode: String
    ) async throws -> Int? {
        try await documentCount(table: table, filters: queryFilters, logicMode: logicMode, background: true)
    }

    func fetchExactRowCount(
        table: String,
        schema: String?,
        queryFilters: [PluginQueryFilter],
        logicMode: String
    ) async throws -> Int? {
        try await documentCount(table: table, filters: queryFilters, logicMode: logicMode, background: false)
    }

    private func documentCount(
        table: String,
        filters: [PluginQueryFilter],
        logicMode: String,
        background: Bool
    ) async throws -> Int? {
        let filterJson = filterQueryBuilder(for: table)
            .buildFilterDocument(from: filters, logicMode: logicMode)
        return try await documentCount(table: table, filterDocument: filterJson, background: background)
    }

    func documentCount(table: String, filterDocument: String, background: Bool) async throws -> Int? {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        let count = try await conn.countDocuments(
            database: currentDb, collection: table, filter: filterDocument, background: background
        )
        return Int(count)
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }
        // An export names the collection's database, which need not be the one the session is on.
        let database = schema?.nilIfEmpty ?? currentDb

        let entry: MongoDBNamespaceEntry?
        do {
            entry = try await namespaceEntry(named: table, in: database, conn: conn)
        } catch {
            Self.logger.debug("Failed to fetch collection info for \(table): \(error.localizedDescription)")
            entry = nil
        }
        if let entry, entry.isView {
            return MongoDBNamespaceDDL.text(name: table, entry: entry, indexes: [])
        }

        let indexes: [MongoDBIndexEntry]
        do {
            indexes = try await indexEntries(of: table, in: database, conn: conn)
        } catch {
            Self.logger.debug("Failed to fetch indexes for \(table): \(error.localizedDescription)")
            indexes = []
        }
        return MongoDBNamespaceDDL.text(name: table, entry: entry, indexes: indexes)
    }

    /// The `collMod` that redefines the view in place, which is what Edit View Definition runs. The
    /// statement that creates it is in `fetchTableDDL`, where Show DDL and Copy DDL read it.
    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }
        guard let statement = try await namespaceEntry(named: view, in: currentDb, conn: conn)?.collModStatement() else {
            throw MongoDBPluginError.viewNotFound(view)
        }
        return statement
    }

    private func namespaceEntry(
        named name: String,
        in database: String,
        conn: MongoDBConnection
    ) async throws -> MongoDBNamespaceEntry? {
        try await conn.listNamespaces(database: database, named: name)
            .lazy
            .compactMap(MongoDBNamespaceEntry.init(json:))
            .first { $0.name == name }
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        let db = currentDb

        do {
            let result = try await conn.runCommand(
                "{\"collStats\": \"\(escapeJsonString(table))\"}", database: db
            )
            if let stats = result.first {
                let count = (stats["count"] as? Int64) ?? (stats["count"] as? Int).map(Int64.init)
                let totalIndexSize = (stats["totalIndexSize"] as? Int64)
                    ?? (stats["totalIndexSize"] as? Int).map(Int64.init)
                let storageSize = (stats["storageSize"] as? Int64)
                    ?? (stats["storageSize"] as? Int).map(Int64.init)
                let totalSize: Int64? = {
                    guard let s = storageSize, let idx = totalIndexSize else { return nil }
                    return s + idx
                }()

                return PluginTableMetadata(
                    tableName: table, dataSize: storageSize, indexSize: totalIndexSize,
                    totalSize: totalSize, rowCount: count, comment: nil
                )
            }
        } catch {
            Self.logger.debug("collStats failed for \(table): \(error.localizedDescription)")
        }

        return PluginTableMetadata(
            tableName: table, dataSize: nil, indexSize: nil,
            totalSize: nil, rowCount: nil, comment: nil
        )
    }

    func fetchDatabases() async throws -> [String] {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }
        return try await conn.listDatabases()
    }

    func fetchSchemas() async throws -> [String] { [] }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        let systemDatabases = ["admin", "config", "local"]
        let isSystem = systemDatabases.contains(database)

        do {
            let result = try await conn.runCommand("{\"dbStats\": 1}", database: database)
            if let stats = result.first {
                let collections = (stats["collections"] as? Int)
                    ?? (stats["collections"] as? Int64).map(Int.init)
                let dataSize = (stats["dataSize"] as? Int64)
                    ?? (stats["dataSize"] as? Int).map(Int64.init)
                return PluginDatabaseMetadata(
                    name: database, tableCount: collections,
                    sizeBytes: dataSize, isSystemDatabase: isSystem
                )
            }
        } catch {
            Self.logger.debug("dbStats failed for \(database): \(error.localizedDescription)")
        }

        return PluginDatabaseMetadata(
            name: database, tableCount: nil, sizeBytes: nil, isSystemDatabase: isSystem
        )
    }

    func createDatabaseFormSpec() async throws -> PluginCreateDatabaseFormSpec? {
        PluginCreateDatabaseFormSpec(
            fields: [],
            textInputs: [
                PluginCreateDatabaseFormSpec.TextInput(
                    id: MongoDBCreateDatabasePlan.firstCollectionFieldId,
                    label: String(localized: "First Collection"),
                    placeholder: String(localized: "Collection name"),
                    isRequired: true
                )
            ],
            footnote: String(localized: "MongoDB stores a database only once it holds a collection, so a new database needs its first one.")
        )
    }

    func createDatabase(_ request: PluginCreateDatabaseRequest) async throws {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        try MongoDBNameValidator.validateDatabaseName(request.name)
        let collection = MongoDBCreateDatabasePlan.firstCollectionName(
            from: request.values,
            databaseName: request.name
        )
        try MongoDBNameValidator.validateCollectionName(collection, inDatabase: request.name)

        _ = try await conn.runCommand(
            "{\"create\": \"\(escapeJsonString(collection))\"}",
            database: request.name
        )
    }

    /// `renameCollection` runs against `admin` and nowhere else, and it names both sides with the
    /// full `database.collection`, so the two halves cannot be quoted or qualified the way a SQL
    /// driver's would be. Atlas grants only the same-database form, which is all this offers.
    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }
        let database = schema ?? currentDb
        let from = "\"\(escapeJsonString("\(database).\(name)"))\""
        let to = "\"\(escapeJsonString("\(database).\(newName)"))\""
        _ = try await conn.runCommand(
            "{\"renameCollection\": \(from), \"to\": \(to)}",
            database: "admin"
        )
    }

    /// A collection drop is a shell statement, not a SQL one: `db.getCollection("<name>").drop()`.
    /// The app-level fallback would emit `DROP TABLE <name>`, which the Mongo shell parser rejects.
    /// Mongo has no schemas or cascade, so both are ignored.
    func dropObjectStatement(name: String, objectType: String, schema: String?, cascade: Bool) -> String? {
        MongoDBObjectStatements.drop(name)
    }

    func truncateTableStatements(table: String, schema: String?, cascade: Bool) -> [String]? {
        [MongoDBObjectStatements.truncate(table)]
    }

    // MARK: - Collection Creation

    func generateCreateTableSQL(definition: PluginCreateTableDefinition) -> String? {
        MongoDBCollectionDDL.createCollectionStatement(for: definition)
    }

    func generateAddIndexSQL(table: String, index: PluginIndexDefinition) -> String? {
        MongoDBCollectionDDL.createIndexStatement(collection: table, index: index)
    }

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        MongoFieldChange.refusal(for: operation) ?? MongoDBCollectionDDL.refusal(for: operation)
    }

    var unsupportedIndexTypes: Set<String> { MongoDBCollectionDDL.unsupportedIndexTypes }

    func dropDatabase(name: String) async throws {
        guard let conn = mongoConnection else {
            throw MongoDBPluginError.notConnected
        }

        _ = try await conn.runCommand("{\"dropDatabase\": 1}", database: name)
    }

    // MARK: - Database Switching

    // The one connect picked when the connection names none, so the app browses it and the terminal opens it.
    var currentDatabase: String? {
        let database = reportedDatabaseLock.withLock { reportedDatabase }
        return database.isEmpty ? nil : database
    }

    func switchDatabase(to database: String) async throws {
        // Every scoped execution re-pins the driver to its tab's database, so this is called with
        // the same name over and over. Only a real change moves the shell, or a `use` inside a
        // script would be undone before the next statement ran.
        guard database != currentDb else { return }
        currentDb = database
        scriptRuntime?.rebindDatabase(database)
    }


    // MARK: - View Templates

    func createViewTemplate() -> String? {
        "db.createView(\"view_name\", \"source_collection\", [\n  {\"$match\": {}},\n  {\"$project\": {\"_id\": 1}}\n])"
    }

    func editViewFallbackTemplate(viewName: String) -> String? {
        MongoDBObjectStatements.redefineViewTemplate(viewName)
    }

    // MARK: - Query Building

    func buildBrowseQuery(
        table: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        let builder = MongoDBQueryBuilder()
        return builder.buildBaseQuery(
            collection: table, sortColumns: sortColumns,
            columns: columns, limit: limit, offset: offset
        )
    }

    func buildFilteredQuery(
        table: String,
        schema: String?,
        queryFilters: [PluginQueryFilter],
        logicMode: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int,
        columnKinds: [String: PluginColumnKind]
    ) -> String? {
        let builder = filterQueryBuilder(for: table)
        return builder.buildQuery(
            collection: table,
            filterDocument: builder.buildFilterDocument(from: queryFilters, logicMode: logicMode),
            sortColumns: sortColumns, columns: columns, limit: limit, offset: offset
        )
    }

    func generateRowWrites(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) throws -> [PluginRowWrite]? {
        try generateRowWrites(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns, changes: changes,
            insertedRowData: insertedRowData, deletedRowIndices: deletedRowIndices,
            insertedRowIndices: insertedRowIndices, context: PluginRowWriteContext()
        )
    }

    // Typed by what was learned of the collection in the database the writes run in, which a script's `use` can have
    // moved the shell away from.
    func generateRowWrites(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>,
        context: PluginRowWriteContext
    ) throws -> [PluginRowWrite]? {
        let generator = writeGenerator(for: table, columns: columns, database: context.database, rowLocators: context.rowLocators)
        return try generator.generateRowWrites(
            from: changes, insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices
        )
    }

    func generateIdentityPreservingInsert(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        rows: [[PluginCellValue]],
        absentCells: [Int: Set<Int>]
    ) -> [(statement: String, parameters: [PluginCellValue])]? {
        generateIdentityPreservingInsert(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns, rows: rows,
            absentCells: absentCells, context: PluginRowWriteContext()
        )
    }

    func generateIdentityPreservingInsert(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        rows: [[PluginCellValue]],
        absentCells: [Int: Set<Int>],
        context: PluginRowWriteContext
    ) -> [(statement: String, parameters: [PluginCellValue])]? {
        let generator = writeGenerator(for: table, columns: columns, database: context.database, rowLocators: context.rowLocators)
        return generator.generateRestore(rows: rows, absentCells: absentCells)
    }

    // Reads use the same typed predicate as writes, before any cursor limit can hide the row.
    func identityFilter(locator: String) throws -> String {
        try MongoDBStatementGenerator.identityFilter(locator: locator)
    }

    func buildLocatorQuery(table: String, schema: String?, locators: [String], columns: [String]) -> String? {
        guard !locators.isEmpty,
              let filters = try? locators.map(MongoDBStatementGenerator.identityFilter(locator:)) else { return nil }
        let filter = "{\"$or\": [\(filters.joined(separator: ", "))]}"
        let query = MongoDBQueryBuilder().buildQuery(collection: table, filterDocument: filter, limit: locators.count)
        return query + #".collation({"locale":"simple"})"#
    }

    private func writeGenerator(for table: String, columns: [String], database: String?, rowLocators: [Int: String]) -> MongoDBStatementGenerator {
        let key = columnKindKey(table, database: database)
        return columnKindLock.withLock {
            let declared = declaredSchemasByCollection[key] ?? .empty
            return MongoDBStatementGenerator(
                collectionName: table,
                columns: columns,
                columnKinds: columnKindsByCollection[key] ?? [:],
                declaredKinds: declared.valueKinds,
                identityKinds: identityKindsByCollection[key],
                rowLocators: rowLocators, readNumberKinds: numberKinds.kinds(ofRows: rowLocators, collection: key),
                fieldKinds: fieldKindsByCollection[key] ?? .empty,
                binarySubtypes: binarySubtypesByCollection[key] ?? .empty,
                declaredBinaryFields: Self.binaryFields(declaredBy: declared),
                capabilities: { MongoDBCapabilities.parse(self.serverVersion) }
            )
        }
    }

    private static func binaryFields(declaredBy schema: MongoDBCollectionSchema) -> Set<String> {
        Set(schema.fields.filter { $0.bsonTypes.filter { $0 != "null" } == ["binData"] }.map(\.name))
    }

    // MARK: - Streaming

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamRows(query: query, context: PluginStatementContext())
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginExportStreamElement.cells(streamExportRows(query: query, context: context))
    }

    func streamExportRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        guard let conn = mongoConnection else {
            return AsyncThrowingStream { $0.finish(throwing: MongoDBPluginError.notConnected) }
        }

        let trimmed = MongoShellCommandLine.rewrite(
            query.trimmingCharacters(in: .whitespacesAndNewlines)
        )
        let db = currentDb
        let access = MongoScriptAccess(context)
        let shell = MongoScriptRuntime.Shell(context)

        guard let runtime = scriptRuntime else {
            return AsyncThrowingStream { $0.finish(throwing: MongoDBPluginError.notConnected) }
        }
        let timeout = conn.queryTimeoutMS

        return AsyncThrowingStream(bufferingPolicy: .bufferingOldest(PluginRowStream.boundedBufferBatches)) { continuation in
            let work = Task {
                do {
                    switch try await runtime.exportPlan(for: trimmed, database: db, access: access, shell: shell) {
                    case .cursor(let plan, let databaseSwitch, let writes):
                        if let databaseSwitch { self.currentDb = databaseSwitch }
                        let census = MongoFieldCensus.request(
                            for: plan, limit: PluginRowLimits.emergencyMax, timeoutMS: timeout
                        )
                        if let refusal = Self.exportRefusal(plan, census: census, timeoutMS: timeout, access: access) {
                            throw MongoScriptStatementFailure.carrying(
                                MongoScriptError(refusal), databaseSwitch: databaseSwitch, writes: writes
                            )
                        }
                        let inner = plan.isFind
                            ? conn.streamFind(
                                database: plan.database, collection: plan.collection,
                                filter: plan.filter,
                                optionsJson: plan.options.findOptionsJson(
                                    limit: PluginRowLimits.emergencyMax, timeoutMS: timeout
                                ),
                                census: census
                            )
                            : conn.streamAggregate(
                                database: plan.database, collection: plan.collection,
                                pipeline: plan.pipeline,
                                optionsJson: plan.options.aggregateOptionsJson(timeoutMS: timeout),
                                census: census
                            )
                        do {
                            for try await element in inner {
                                try Task.checkCancellation()
                                guard await PluginRowStream.deliver(element, to: continuation) else { break }
                            }
                        } catch {
                            throw MongoScriptStatementFailure.carrying(
                                error, databaseSwitch: databaseSwitch, writes: writes
                            )
                        }
                    case .result(let outcome):
                        if let switched = outcome.databaseSwitch { self.currentDb = switched }
                        await self.deliverMaterialised(outcome, to: continuation)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: self.reportedError(error))
                }
            }
            // A consumer that stops reading has to stop the cursor too, or it keeps draining the
            // whole query and holds the leased driver busy.
            continuation.onTermination = { @Sendable _ in work.cancel() }
        }
    }

    // An export only reads, whatever the statement was sent as, and its plan runs outside the host's checks, so every
    // document it would send is checked here.
    private static func exportRefusal(
        _ plan: MongoScriptCursorPlan,
        census: MongoFieldCensus.Request?,
        timeoutMS: Int32,
        access: MongoScriptAccess
    ) -> String? {
        var pipelines = [census?.pipeline, census?.optionsJson]
        var findDocuments: [String?] = []
        if plan.isFind {
            findDocuments = [plan.filter, plan.options.findOptionsJson(limit: PluginRowLimits.emergencyMax, timeoutMS: timeoutMS)]
        } else {
            pipelines += [plan.pipeline, plan.options.aggregateOptionsJson(timeoutMS: timeoutMS)]
        }
        let sentPipelines = pipelines.compactMap { $0 }
        if sentPipelines.contains(where: MongoScriptAccessPolicy.writesThroughPipeline) {
            return MongoScriptText.refusedWritingPipelineInExport
        }
        let sent = sentPipelines + findDocuments.compactMap { $0 }
        guard !access.allowsServerCode, sent.contains(where: MongoScriptAccessPolicy.holdsServerCode) else { return nil }
        return MongoScriptRefusal.serverCode(plan.isFind ? "find" : "aggregate").message
    }

    /// Hands over a statement that had already run by the time the export asked, rather than
    /// running it a second time. Nested values render the way a streamed cursor renders them, so
    /// one export never mixes two spellings.
    private func deliverMaterialised(
        _ outcome: MongoScriptStatementResult,
        to continuation: AsyncThrowingStream<PluginExportStreamElement, Error>.Continuation
    ) async {
        let result = MongoScriptResultBuilder.result(
            for: outcome,
            startTime: Date(),
            documents: { documents, collection, isTruncated in
                self.buildPluginResult(
                    from: documents, startTime: Date(),
                    isTruncated: isTruncated, collection: collection,
                    recordsKinds: outcome.returnsStoredDocuments(in: self.currentDb),
                    filteredFields: outcome.find?.filteredFields ?? []
                )
            }
        )
        if !result.columns.isEmpty {
            var header = PluginStreamHeader(columns: result.columns, columnTypeNames: result.columnTypeNames)
            if result.isTruncated { header.rowLimit = result.rows.count }
            guard await PluginRowStream.deliver(.header(header), to: continuation) else { return }
        }
        if !result.rows.isEmpty {
            _ = await PluginRowStream.deliver(.rows(result.rows, documents: result.exportDocuments), to: continuation)
        }
    }

    // MARK: - Result Building

    private func buildPluginResult(
        from read: MongoReadDocuments,
        startTime: Date,
        isTruncated: Bool = false,
        collection: String = "",
        declared: MongoDBCollectionSchema = .empty,
        recordsKinds: Bool = false,
        filteredFields: Set<String> = []
    ) -> PluginQueryResult {
        let interval = MongoReadTrace.signposter.beginInterval("Build result", "\(read.dictionaries.count) documents")
        defer { MongoReadTrace.signposter.endInterval("Build result", interval) }
        let documents = read.dictionaries
        if documents.isEmpty {
            return PluginQueryResult(
                columns: [], columnTypeNames: [],
                rows: [], rowsAffected: 0,
                executionTime: Date().timeIntervalSince(startTime)
            )
        }

        let sampled = BsonDocumentFlattener.unionColumns(from: documents)
        let sampledKinds = BsonDocumentFlattener.columnKinds(
            for: sampled, documents: documents, representation: uuidRepresentation
        )
        if recordsKinds {
            rememberColumnKinds(sampledKinds, for: sampled, collection: collection)
            rememberFilterKinds(
                from: documents, columns: sampled, kinds: sampledKinds, collection: collection, keeping: filteredFields
            )
            rememberIdentityKinds(of: documents, collection: collection)
            rememberBinarySubtypes(of: documents, collection: collection)
            rememberFieldKinds(of: documents, collection: collection)
            if !collection.isEmpty { numberKinds.remember(read, representation: uuidRepresentation, collection: columnKindKey(collection)) }
        }
        let unseen = MongoDBCollectionShape.declaredColumnsMissing(from: sampled, schema: declared)
        let columns = sampled + unseen
        let kinds = sampledKinds + unseen.map { declared.field(named: $0)?.valueKind ?? .null }
        let typeNames = sampledKinds.map { BsonDocumentFlattener.typeName(for: $0, representation: uuidRepresentation) }
            + unseen.map { declaredTypeName(of: $0, in: declared) }
        let rows = BsonDocumentFlattener.flatten(
            documents: documents, columns: columns, kinds: kinds,
            representation: uuidRepresentation, stored: read.canonical
        )

        var result = PluginQueryResult(
            columns: columns, columnTypeNames: typeNames,
            rows: rows, rowsAffected: 0,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: isTruncated
        )
        result.absentCells = BsonDocumentFlattener.absentCells(of: documents, columns: columns)
        result.exportDocuments = try? MongoExportDocument.read(read, representation: uuidRepresentation)
        return result
    }

    // MARK: - Helpers

    private func escapeJsonString(_ value: String) -> String {
        var result = ""
        result.reserveCapacity((value as NSString).length)
        for scalar in value.unicodeScalars {
            switch scalar {
            case "\\": result += "\\\\"
            case "\"": result += "\\\""
            case "\n": result += "\\n"
            case "\r": result += "\\r"
            case "\t": result += "\\t"
            default:
                if scalar.value < 0x20 {
                    result += String(format: "\\u%04x", scalar.value)
                } else {
                    result.unicodeScalars.append(scalar)
                }
            }
        }
        return result
    }

    private func rememberColumnKinds(_ kinds: [BsonValueKind], for columns: [String], collection: String) {
        guard !collection.isEmpty else { return }
        var byName: [String: BsonValueKind] = [:]
        for (index, name) in columns.enumerated() where index < kinds.count {
            byName[name] = kinds[index]
        }
        let key = columnKindKey(collection)
        columnKindLock.withLock { columnKindsByCollection[key] = byName }
    }

    /// Recorded from the documents a browse already fetched, on the session driver that will
    /// build the filter. Sampling through `sampleFieldPaths` cannot do it: that call is routed
    /// through `MetadataConnectionPool`, so it lands on a different driver instance whose cache
    /// the filter path never reads.
    private func rememberFilterKinds(
        from documents: [[String: Any]],
        columns: [String],
        kinds: [BsonValueKind],
        collection: String,
        keeping filteredFields: Set<String> = []
    ) {
        guard !collection.isEmpty, !documents.isEmpty else { return }
        let sampled = Array(documents.prefix(MongoStreamProjection.sampleSize))
        var learned = BsonDocumentFlattener.fieldPathKinds(from: sampled, representation: uuidRepresentation)
        for (index, name) in columns.enumerated() where index < kinds.count {
            learned[name] = kinds[index]
        }
        let key = columnKindKey(collection)
        columnKindLock.withLock {
            filterKindsByCollection[key] = Self.kinds(
                learned, keepingFrom: filterKindsByCollection[key] ?? [:], of: filteredFields
            )
        }
    }

    // A filtered page holds only the values its filter let through, so it says nothing about the fields it filtered
    // on or the paths under them, which an `$elemMatch` names relative to its array: a field holding 1 and "1"
    // filtered by `!= 1` returns only strings. Those keep what was known of them, an unknown kind included, or the
    // page's count, typed again after the page, would count other documents.
    static func kinds(
        _ page: [String: BsonValueKind],
        keepingFrom previous: [String: BsonValueKind],
        of filteredFields: Set<String>
    ) -> [String: BsonValueKind] {
        guard !filteredFields.isEmpty else { return page }
        var merged = page
        for path in Set(page.keys).union(previous.keys) where isUnder(path, anyOf: filteredFields) {
            merged[path] = previous[path]
        }
        return merged
    }

    private static func isUnder(_ path: String, anyOf fields: Set<String>) -> Bool {
        var candidate = Substring(path)
        while true {
            if fields.contains(String(candidate)) { return true }
            guard let dot = candidate.lastIndex(of: ".") else { return false }
            candidate = candidate[..<dot]
        }
    }

    /// Added to rather than replaced, so a value keeps its subtype after another page or another tab
    /// of the same collection is read, and a value seen with two subtypes stays ambiguous. Past the
    /// cap the collection starts over from this page: a value no longer found is refused, not guessed.
    private func rememberBinarySubtypes(of documents: [[String: Any]], collection: String) {
        guard !collection.isEmpty else { return }
        let page = MongoDBBinarySubtypes.recording(documents)
        guard !page.isEmpty else { return }
        let key = columnKindKey(collection)
        columnKindLock.withLock {
            let merged = (binarySubtypesByCollection[key] ?? .empty).merging(page)
            binarySubtypesByCollection[key] = merged.count > Self.binarySubtypeLimit ? page : merged
        }
    }

    private static let binarySubtypeLimit = 50_000

    /// Added to rather than replaced, for the same reason as the binary subtypes: a string an earlier
    /// page held still makes a text that opens with `{` ambiguous after a later page held none.
    private func rememberFieldKinds(of documents: [[String: Any]], collection: String) {
        guard !collection.isEmpty else { return }
        let page = MongoDBFieldKinds.recording(documents, representation: uuidRepresentation)
        guard !page.isEmpty else { return }
        let key = columnKindKey(collection)
        columnKindLock.withLock {
            fieldKindsByCollection[key] = (fieldKindsByCollection[key] ?? .empty).merging(page)
        }
    }

    // Added to rather than replaced: a row keeps the `_id` kinds every find of its collection held, so a later read of
    // one document, a value lookup or another tab's, never types the `_id` of a row it did not return.
    private func rememberIdentityKinds(of documents: [[String: Any]], collection: String) {
        guard !collection.isEmpty else { return }
        let held = Set(documents.compactMap { $0[MongoDBCollectionDDL.idField] }.filter { !($0 is NSNull) }.map {
            BsonDocumentFlattener.valueKind(for: $0, representation: uuidRepresentation)
        })
        guard !held.isEmpty else { return }
        let key = columnKindKey(collection)
        columnKindLock.withLock { identityKindsByCollection[key, default: []].formUnion(held) }
    }

    /// Kinds a filter can be typed against: the flat columns the grid shows, plus every nested
    /// path the picker offers. Without the nested half, a filter on a nested Date or ObjectId is
    /// compared as a string and MongoDB's type bracketing returns nothing.
    private func filterKinds(for collection: String, database: String?) -> [String: BsonValueKind] {
        let key = columnKindKey(collection, database: database)
        return columnKindLock.withLock {
            (declaredSchemasByCollection[key]?.valueKinds ?? [:])
                .merging(filterKindsByCollection[key] ?? [:]) { _, sampled in sampled }
        }
    }

    func filterQueryBuilder(for collection: String, database: String? = nil) -> MongoDBQueryBuilder {
        let normalizer = rawFilterNormalizer
        return MongoDBQueryBuilder(
            columnKinds: filterKinds(for: collection, database: database),
            rawFilterNormalizer: { normalizer.normalize($0) },
            matchesShownText: MongoDBCapabilities.parse(mongoConnection?.knownServerVersion).supportsRegexMatch
        )
    }

    /// Two databases can hold a collection of the same name with different field types.
    private func columnKindKey(_ collection: String, database: String? = nil) -> String {
        MongoCollectionCacheKey.key(database: database ?? currentDb, collection: collection)
    }

    /// A Structure save renamed or removed fields on another connection, so the fields and types
    /// this driver learned from the collection's documents and its validator no longer hold: a
    /// later page would reuse the declared schema, and a write would type a renamed field by its old
    /// name. Dropped in every database, since the save's database need not be this driver's.
    func tableDefinitionDidChange(table: String, schema: String?) {
        let isStale = { (key: String) in MongoCollectionCacheKey.names(key, collection: table) }
        columnKindLock.withLock {
            columnKindsByCollection = columnKindsByCollection.filter { !isStale($0.key) }
            filterKindsByCollection = filterKindsByCollection.filter { !isStale($0.key) }
            declaredSchemasByCollection = declaredSchemasByCollection.filter { !isStale($0.key) }
            identityKindsByCollection = identityKindsByCollection.filter { !isStale($0.key) }
        }
        numberKinds.forget(collectionsWhere: isStale)
    }
}

// MARK: - Error

nonisolated enum MongoDBPluginError: Error {
    case notConnected
    case viewNotFound(String)
}

nonisolated extension MongoDBPluginError: PluginDriverError {
    var pluginErrorMessage: String {
        switch self {
        case .notConnected: return String(localized: "Not connected to MongoDB")
        case .viewNotFound(let name): return String(format: String(localized: "No view named %@ in this database"), name)
        }
    }
}

nonisolated extension MongoScriptAccess {
    init(_ context: PluginStatementContext) {
        self.init(
            writes: !context.readOnly,
            allowsDestructive: !context.readOnly && context.allowsDestructive,
            allowsServerCode: context.allowsServerCode
        )
    }
}

nonisolated extension MongoScriptRuntime.Shell {
    init(_ context: PluginStatementContext) {
        self = context.origin == .external ? .external : .app
    }
}
