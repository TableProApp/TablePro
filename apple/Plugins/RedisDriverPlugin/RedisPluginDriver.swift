//
//  RedisPluginDriver.swift
//  RedisDriverPlugin
//
//  Redis PluginDatabaseDriver implementation.
//  Parses Redis CLI commands and dispatches to RedisPluginConnection.
//  Adapted from TablePro's RedisDriver for the plugin architecture.
//

import Foundation
import os
import OSLog
import TableProPluginKit
import TableProRedisCore

extension Array where Element == String? {
    var asCells: [PluginCellValue] { map(PluginCellValue.fromOptional) }
}

extension Array where Element == String {
    var asCells: [PluginCellValue] { map(PluginCellValue.text) }
}

extension Array where Element == [String?] {
    var asCellRows: [[PluginCellValue]] { map { $0.map(PluginCellValue.fromOptional) } }
}

extension Array where Element == [String] {
    var asCellRows: [[PluginCellValue]] { map { $0.map(PluginCellValue.text) } }
}

final class RedisPluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    private let config: DriverConnectionConfig
    private let channelLock = NSLock()
    private var _redisConnection: (any RedisCommandChannel)?
    // The main thread reads the server identity through it while a connect or disconnect swaps it.
    private var redisConnection: (any RedisCommandChannel)? {
        get { channelLock.withLock { _redisConnection } }
        set { channelLock.withLock { _redisConnection = newValue } }
    }
    // Shared by every node connection the channel opens, so a Stop holds back a command whichever node it waits for.
    private let statementTickets = PluginStatementTickets()

    var pubSubConnection: RedisPluginConnection? { redisConnection?.pubSubConnection() }

    private static let logger = Logger(subsystem: "com.TablePro.RedisDriver", category: "RedisPluginDriver")

    static let maxKeyBrowseScan = 10_000

    /// The commands the app queued into the block it opened, in the order it queued them, so
    /// ``commitTransaction`` can name the ones `EXEC` reports as failed. A user is free to type
    /// their own `MULTI` on the same session, so the list is a best effort that
    /// ``RedisTransactionOutcome`` falls back from rather than a promise, and it is bounded because
    /// nothing but a user's own typing decides how long a block gets.
    private static let maxRecordedQueuedCommands = 10_000

    private let queuedCommandsLock = NSLock()
    private var queuedCommands: [String] = []
    // Counted past the label cap: a conditional write EXEC skipped has to fail the save wherever it sits.
    private var queuedCount = 0
    private var conditionalPositions: Set<Int> = []

    // Only a staging key this driver generated is ever deleted on a failed write: a leftover one the
    // user renames from the grid is their data.
    private let stagingLock = NSLock()
    private var issuedStagingTokens: Set<String> = []
    private static let maxIssuedStagingTokens = 10_000

    let shownValues = RedisShownValues()

    // The key browses paged forward, by what they list, so the next page continues each from its saved cursor.
    private let keyBrowseLock = NSLock()
    private var keyBrowseWalks: [RedisKeyBrowseWalk.Scope: RedisKeyBrowseWalk] = [:]
    private var keyBrowseOrder: [RedisKeyBrowseWalk.Scope] = []
    private static let maxKeyBrowseWalks = 8

    func savedKeyBrowseWalk(for scope: RedisKeyBrowseWalk.Scope) -> RedisKeyBrowseWalk? {
        keyBrowseLock.withLock { keyBrowseWalks[scope] }
    }

    func saveKeyBrowseWalk(_ walk: RedisKeyBrowseWalk) {
        keyBrowseLock.withLock {
            keyBrowseWalks[walk.scope] = walk
            keyBrowseOrder.removeAll { $0 == walk.scope }
            keyBrowseOrder.append(walk.scope)
            while keyBrowseOrder.count > Self.maxKeyBrowseWalks {
                keyBrowseWalks[keyBrowseOrder.removeFirst()] = nil
            }
        }
    }

    var serverVersion: String? {
        redisConnection?.serverVersion()
    }

    var serverIdentity: PluginServerIdentity? {
        guard let release = redisConnection?.serverRelease() else { return nil }
        return PluginServerIdentity(product: release.product, version: release.version)
    }

    var capabilities: PluginCapabilities {
        var supported: PluginCapabilities = [.truncateTable, .cancelQuery, .columnDefaultMarks]
        if redisConnection?.supportsTransactions ?? true { supported.insert(.transactions) }
        return supported
    }

    func quoteIdentifier(_ name: String) -> String { name }

    func defaultExportQuery(table: String) -> String? {
        RedisQueryBuilder().buildExportQuery(database: RedisDatabaseIndex.parse(table))
    }

    init(config: DriverConnectionConfig) {
        self.config = config
    }

    // MARK: - Connection Management

    func connect() async throws {
        try await connect(reportingStage: { _ in })
    }

    func connect(reportingStage report: @escaping ConnectionStageReporter) async throws {
        let mode = RedisConnectionMode.resolve(additionalFields: config.additionalFields)
        let channel = try makeChannel(for: mode)
        do {
            try await channel.connect(reportingStage: report)
            try await verifyServerMode(mode, on: channel)
            try await channel.finishConnecting()
            try Task.checkCancellation()
        } catch {
            channel.disconnect()
            throw error
        }
        redisConnection = channel
    }

    private func makeChannel(for mode: RedisConnectionMode) throws -> any RedisCommandChannel {
        let connectTimeout = RedisConnectTimeout(additionalFields: config.additionalFields)
        let username = config.username.isEmpty ? nil : config.username
        let password = config.password.isEmpty ? nil : config.password
        let database = RedisDatabaseIndex.resolve(additionalFields: config.additionalFields, database: config.database)

        switch mode {
        case .standalone:
            return RedisPluginConnection(
                host: config.host,
                port: config.port,
                username: username,
                password: password,
                database: database,
                sslConfig: config.ssl,
                tlsServerName: config.tunneledServerName,
                connectTimeoutMilliseconds: connectTimeout.milliseconds
            )
        case .sentinel:
            let sentinels = RedisHostListParser.parse(
                config.additionalFields[RedisSentinelFieldKey.hosts] ?? "",
                defaultPort: RedisSentinelFieldKey.defaultPort
            )
            let group = (config.additionalFields[RedisSentinelFieldKey.masterName] ?? "")
                .trimmingCharacters(in: .whitespaces)
            let transport = HiredisSentinelTransport(
                username: trimmedField(RedisSentinelFieldKey.username),
                password: trimmedField(RedisSentinelFieldKey.password),
                sslConfig: config.ssl
            )
            return RedisSentinelChannel(
                resolver: RedisSentinelResolver(
                    sentinels: sentinels,
                    group: group,
                    transport: transport,
                    connectTimeoutMilliseconds: connectTimeout.milliseconds
                ),
                group: group,
                username: username,
                password: password,
                database: database,
                sslConfig: config.ssl,
                connectTimeout: connectTimeout
            )
        case .cluster:
            let seeds = RedisHostListParser.parse(
                config.additionalFields[RedisClusterFieldKey.hosts] ?? "",
                defaultPort: RedisClusterFieldKey.defaultPort
            )
            let sslConfig = config.ssl
            return RedisClusterChannel(seeds: seeds, connectTimeout: connectTimeout) { address, remainingMilliseconds in
                RedisPluginConnection(
                    host: address.host,
                    port: address.port,
                    username: username,
                    password: password,
                    database: 0,
                    sslConfig: sslConfig,
                    connectTimeoutMilliseconds: remainingMilliseconds
                )
            }
        }
    }

    /// Pointing a data mode at a Sentinel port, or Standalone at a cluster member, connects
    /// cleanly and then fails on every real command. INFO says which kind of server answered, so
    /// the mismatch is reported once, at connect, naming the field to change.
    private func verifyServerMode(_ expected: RedisConnectionMode, on channel: any RedisCommandChannel) async throws {
        let info: String?
        if let kept = channel.connectServerInfo {
            info = kept
        } else {
            info = try await channel.executeCommand(["INFO", "server"], scope: .outsideBlock).stringValue
        }
        guard let info, let actual = RedisServerInfo.mode(from: info) else { return }
        let isTunneled = config.additionalFields["preTunnelHost"]?.isEmpty == false
        guard let message = RedisTopologyDiagnostics.mismatch(
            expected: expected, actual: actual, isTunneled: isTunneled
        ) else { return }
        throw RedisPluginError(code: 0, message: message)
    }

    private func trimmedField(_ key: String) -> String? {
        config.additionalFields[key]?.trimmingCharacters(in: .whitespaces).nilIfEmpty
    }

    func disconnect() {
        redisConnection?.disconnect()
        redisConnection = nil
    }

    /// The health monitor asks this on its own schedule, and a reconnect is what it does with a
    /// no. So the only answer worth failing on is the one a reconnect fixes: the session no longer
    /// holds an identity. Any reply at all, an error included, is the server answering on a live
    /// socket, and reconnecting cannot talk a restricted user into `+ping` or hurry a busy script
    /// along.
    ///
    /// A lost socket does not reach here either: `executeCommand` reconnects and replays through
    /// `executeCommandSyncRetrying`. The one session state a replay cannot carry is a user's open
    /// block or watched keys, and the probe never sends into those, so the reconnect reports the
    /// loss to the user's next command instead.
    func ping() async throws {
        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }
        try await conn.probeHealth()
        try await conn.verifyStillPrimary()
    }

    // MARK: - Query Execution

    func execute(query: String) async throws -> PluginQueryResult {
        let startTime = Date()

        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }

        let operation = try RedisCommandParser.parse(query)
        return try await executeOperation(operation, connection: conn, startTime: startTime)
    }

    /// `+QUEUED` is the honest answer for a command the user sent into an open block, so it is the
    /// result rather than an error: the block is theirs to end, and `EXEC` will report every reply.
    static let queuedStatus = "QUEUED"

    func recordQueued(_ command: String, mustApply: Bool = false) {
        queuedCommandsLock.lock()
        if mustApply { conditionalPositions.insert(queuedCount) }
        queuedCount += 1
        if queuedCommands.count < Self.maxRecordedQueuedCommands { queuedCommands.append(command) }
        queuedCommandsLock.unlock()
    }

    func issueStagingToken() -> String {
        let token = UUID().uuidString.lowercased()
        stagingLock.withLock {
            if issuedStagingTokens.count >= Self.maxIssuedStagingTokens { issuedStagingTokens.removeAll() }
            issuedStagingTokens.insert(token)
        }
        return token
    }

    func isIssuedStagingKey(_ key: String) -> Bool {
        guard let token = RedisConditionalWrite.stagingToken(in: key) else { return false }
        return stagingLock.withLock { issuedStagingTokens.contains(token) }
    }

    private func takeQueuedCommands() -> (labels: [String], conditional: Set<Int>) {
        queuedCommandsLock.lock()
        defer { queuedCommandsLock.unlock() }
        let recorded = (labels: queuedCommands, conditional: conditionalPositions)
        resetQueuedCommands()
        return recorded
    }

    private func clearQueuedCommands() {
        queuedCommandsLock.lock()
        resetQueuedCommands()
        queuedCommandsLock.unlock()
    }

    private func resetQueuedCommands() {
        queuedCommands = []
        queuedCount = 0
        conditionalPositions = []
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await execute(query: query)
    }

    // Host cleanup after a Stop comes here too, so only a statement the host marks as the user's takes a ticket.
    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        guard context.isUserStatement else { return try await execute(query: query) }
        return try await asUserCommand { try await execute(query: query) }
    }

    // The user's statements, which reach `execute(query:)` like the host's own cleanup does. Run under a ticket, the
    // commands they send are held back by a Stop that lands before they go out.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await asUserCommand {
            try await PluginParameterBinder.withHostContext(context) {
                guard let byteLimit = context.resultByteLimit else {
                    return try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
                }
                let bounds = RedisReadBounds(rowCap: rowCap, byteLimit: byteLimit)
                let result = try await RedisReadBounds.$current.withValue(bounds) {
                    try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
                }
                return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
            }
        }
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await asUserCommand {
            try await PluginParameterBinder.withHostContext(context) {
                try await executeParameterized(query: query, parameters: parameters)
            }
        }
    }

    private func asUserCommand<T>(_ body: () async throws -> T) async throws -> T {
        try await statementTickets.ticketed { ticket in
            try await RedisUserCommand.$admission.withValue(
                RedisUserCommand.Admission(tickets: statementTickets, ticket: ticket),
                operation: body
            )
        }
    }

    // MARK: - Query Cancellation

    // Under the ticket lock, so a command either finds its generation cancelled or is held back.
    func cancelQuery() throws {
        statementTickets.stop { redisConnection?.cancelCurrentQuery() }
    }

    func applyQueryTimeout(_ seconds: Int) async throws {}

    // MARK: - Schema Operations

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }
        let listing = try await conn.databaseListing(includingKeyCounts: true)
        return (0 ..< listing.databaseCount).map { index in
            PluginTableInfo(name: "db\(index)", type: "TABLE", rowCount: listing.keyCount(forDatabase: index))
        }
    }

    static let clusterDatabaseName = "db0"

    static func databaseIndex(of name: String) throws -> Int {
        guard let index = RedisDatabaseIndex.parse(name), index >= 0 else {
            let template = String(localized: "%@ is not a Redis database index.")
            throw RedisPluginError(code: 0, message: String(format: template, name))
        }
        return index
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        [
            PluginColumnInfo(name: "Key", dataType: "String", isNullable: false, isPrimaryKey: true),
            PluginColumnInfo(name: "Type", dataType: "String", isNullable: true),
            PluginColumnInfo(name: "TTL", dataType: "Int64", isNullable: true),
            PluginColumnInfo(name: "Length", dataType: "Int64", isNullable: true, isGenerated: true),
            PluginColumnInfo(name: "Value", dataType: "String", isNullable: true),
        ]
    }

    var fetchesAllColumnsInOneRequest: Bool { true }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        let tables = try await fetchTables(schema: schema)
        try PluginNameSpellings.requireDistinctSpellings(tables.map(\.name))
        let columns = try await fetchColumns(table: "", schema: schema)
        var result: [String: [PluginColumnInfo]] = [:]
        for table in tables {
            result[table.name] = columns
        }
        return result
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        []
    }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        []
    }

    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? {
        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }
        guard let index = RedisDatabaseIndex.parse(table) else { return nil }
        return try await conn.keyCount(inDatabase: index)
    }

    /// What `Count Exactly` runs on a database tab. Without it the kit's default answered nil, which
    /// the app reads as "no count", so the button stayed and the estimate was never replaced.
    ///
    /// An unfiltered tab is counted by the same reading the estimate came from: `DBSIZE` and
    /// `INFO keyspace` both report the exact number of keys a database holds. A filtered tab is
    /// counted by scanning with its browse's own `MATCH` glob and `TYPE` scope to the end, without
    /// the cap the browse stops at, because nothing short of the whole scan is exact.
    func fetchExactRowCount(
        table: String,
        schema: String?,
        filters: [(column: String, op: String, value: String)],
        logicMode: String
    ) async throws -> Int? {
        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }
        guard let index = RedisDatabaseIndex.parse(table) else { return nil }

        let builder = RedisQueryBuilder()
        guard builder.honors(filters, logicMode: logicMode) else { return nil }
        let scope = builder.browseScope(filters: filters)
        guard scope.pattern != nil || scope.typeScope != nil else {
            return try await conn.keyCount(inDatabase: index)
        }
        return try await conn.withDatabase(index) {
            try await conn.countKeys(pattern: scope.pattern, type: scope.typeScope)
        }
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }

        let index = try Self.databaseIndex(of: table)
        let keyCount = try await conn.keyCount(inDatabase: index)

        var lines: [String] = [
            "// Redis database: \(table)",
            "// Keys: \(keyCount.map(String.init) ?? "unknown")",
            "// Use SCAN 0 MATCH * COUNT 200 to browse keys",
        ]

        let (keys, typeNames) = try await conn.withDatabase(index) {
            let keys = try await scanAllKeys(connection: conn, pattern: nil, maxKeys: 100)
            return (keys, try await conn.keyTypeNames(keys))
        }
        var typeCounts: [String: Int] = [:]
        for typeName in typeNames.compactMap({ $0 }) {
            typeCounts[typeName, default: 0] += 1
        }

        if !typeCounts.isEmpty {
            lines.append("//")
            lines.append("// Type distribution (sampled \(keys.count) keys):")
            for (type, count) in typeCounts.sorted(by: { $0.key < $1.key }) {
                lines.append("//   \(type): \(count)")
            }
        }

        return lines.joined(separator: "\n")
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        throw NSError(domain: "RedisDriver", code: -1, userInfo: [NSLocalizedDescriptionKey: "Views not supported"])
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }

        let keyCount = try await conn.keyCount(inDatabase: Self.databaseIndex(of: table))
        return PluginTableMetadata(tableName: table, rowCount: keyCount.map(Int64.init))
    }

    func fetchDatabases() async throws -> [String] {
        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }
        let listing = try await conn.databaseListing(includingKeyCounts: false)
        return (0 ..< listing.databaseCount).map { "db\($0)" }
    }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }

        let dbName = database.hasPrefix("db") ? database : "db\(database)"
        let keyCounts = try await conn.keyCountsByDatabase()
        let index = RedisDatabaseIndex.parse(database)
        return PluginDatabaseMetadata(
            name: dbName,
            tableCount: keyCounts.map { counts in index.flatMap { counts[$0] } ?? 0 }
        )
    }

    // MARK: - Schema Support

    var supportsSchemas: Bool { false }
    func fetchSchemas() async throws -> [String] { [] }
    func switchSchema(to schema: String) async throws {}
    var currentSchema: String? { nil }

    // MARK: - Transactions

    var supportsTransactions: Bool { redisConnection?.supportsTransactions ?? true }

    /// `MULTI` does not open a transaction so much as start queueing: every command after it
    /// answers `+QUEUED` in place of its own reply and nothing runs until `EXEC`. So the app's
    /// statements are recorded as they are queued, and `EXEC`'s own reply is what says whether each
    /// of them ran.
    ///
    /// The block is still worth opening for a write the app generated, because a command the server
    /// refuses at queue time aborts the whole block instead of leaving half of it applied. Measured
    /// on Redis 8.10.1: an ACL user without `+expire` running `MULTI; SET b 1; EXPIRE b 10; EXEC`
    /// leaves `EXISTS b` at 0, where the same two commands sent unwrapped leave the `SET` applied.
    func beginTransaction() async throws {
        guard let conn = redisConnection else { throw RedisPluginError.notConnected }
        clearQueuedCommands()
        try await conn.run(["MULTI"], scope: .cleanSession)
    }

    func commitTransaction() async throws {
        guard let conn = redisConnection else { throw RedisPluginError.notConnected }
        let queued = takeQueuedCommands()
        let reply = try await conn.run(["EXEC"])
        let failed = RedisTransactionOutcome.failures(
            inExecReply: reply, queuedCommands: queued.labels, conditionalPositions: queued.conditional
        )
        guard failed.isEmpty else { throw RedisTransactionError(failed: failed) }
    }

    /// `DISCARD` drops a block nothing has applied yet, which is the whole of what Redis can take
    /// back. A block `EXEC` already ran is gone, and the failure `commitTransaction` raises says so.
    func rollbackTransaction() async throws {
        guard let conn = redisConnection else { throw RedisPluginError.notConnected }
        clearQueuedCommands()
        try await conn.run(["DISCARD"])
    }

    // MARK: - Database Switching

    func switchDatabase(to database: String) async throws {
        guard let conn = redisConnection else { throw RedisPluginError.notConnected }
        try await conn.moveToDatabase(Self.databaseIndex(of: database))
    }

    // MARK: - Table Operations

    /// `FLUSHDB` empties whichever database the session is on and names none of its own, so it is
    /// only the right statement for the row the session already points at. The rows here are the
    /// server's databases, and the connection does not switch between them
    /// (`supportsDatabaseSwitching` is false), so a `FLUSHDB` staged from another row emptied the
    /// current database and reported success. Refusing it is what `DatabaseManager.pin` already
    /// does for a tab on a database the session cannot reach.
    func truncateTableStatements(table: String, schema: String?, cascade: Bool) -> [String]? {
        guard let conn = redisConnection else { return nil }
        guard conn.supportsDatabaseSelection else {
            return table == Self.clusterDatabaseName ? ["FLUSHDB"] : nil
        }
        guard let index = RedisDatabaseIndex.parse(table), index == conn.homeDatabase() else { return nil }
        return ["FLUSHDB"]
    }

    /// Redis databases are pre-allocated, so there is nothing to drop and no statement to write.
    func dropObjectStatement(name: String, objectType: String, schema: String?, cascade: Bool) -> String? {
        nil
    }

    // MARK: - View Templates

    func editViewFallbackTemplate(viewName: String) -> String? {
        "-- Redis does not support views"
    }

    // MARK: - Streaming

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        try await boundedQueryFromStream(query: query, rowCap: rowCap)
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginRowStream.makeBounded { continuation, abort in
            let streamTask = Task {
                do {
                    try await self.performStreamRows(query: query, continuation: continuation)
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { streamTask.cancel() }
        }
    }

    private func performStreamRows(
        query: String,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        guard let conn = redisConnection else {
            throw RedisPluginError.notConnected
        }

        let operation = try RedisCommandParser.parse(query)

        switch operation {
        case .scan(_, let pattern, _, let type):
            try await streamScanRows(
                connection: conn, pattern: pattern, typeFilter: type, scope: .session, continuation: continuation
            )
        case .keyBrowse(let pattern, let typeScope, _, _, let database):
            try await conn.withDatabase(database) {
                try await streamScanRows(
                    connection: conn,
                    pattern: pattern,
                    typeFilter: typeScope,
                    scope: .outsideBlock,
                    continuation: continuation
                )
            }
        case .keys(let pattern):
            try await streamKeyRows(connection: conn, pattern: pattern, continuation: continuation)
        default:
            let startTime = Date()
            let result = try await executeOperation(operation, connection: conn, startTime: startTime)
            var header = PluginStreamHeader(
                columns: result.columns,
                columnTypeNames: result.columnTypeNames,
                estimatedRowCount: nil
            )
            if result.isTruncated { header.rowLimit = result.rows.count }
            continuation.yield(.header(header))
            if !result.rows.isEmpty {
                continuation.yield(.rows(result.rows))
            }
            continuation.finish()
        }
    }

    private func streamScanRows(
        connection conn: any RedisCommandChannel,
        pattern: String?,
        typeFilter: String? = nil,
        scope: RedisCommandScope,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        continuation.yield(.header(PluginStreamHeader(
            columns: Self.keyBrowseColumns,
            columnTypeNames: Self.keyBrowseColumnTypeNames,
            estimatedRowCount: nil
        )))

        var cursor = RedisClusterCursor.start
        let batchSize = Self.keySummaryBatchSize

        repeat {
            try Task.checkCancellation()

            let page = try await conn.scanKeyspace(
                cursor: cursor, pattern: pattern, type: typeFilter, count: 1_000, scope: scope
            )
            cursor = page.cursor

            var batchStart = 0
            while batchStart < page.keys.count {
                try Task.checkCancellation()
                let batchEnd = min(batchStart + batchSize, page.keys.count)
                let batchKeys = Array(page.keys[batchStart ..< batchEnd])
                let rowBatch = try await buildKeySummaryRows(keys: batchKeys, connection: conn, stringByteLimit: nil)
                if !rowBatch.isEmpty {
                    _ = await PluginRowStream.deliver(.rows(rowBatch), to: continuation)
                }
                batchStart = batchEnd
            }
        } while cursor != RedisClusterCursor.start

        continuation.finish()
    }

    // KEYS names every match at once; their values are read a batch at a time, each string whole.
    private func streamKeyRows(
        connection conn: any RedisCommandChannel,
        pattern: String,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        let keys = (try await conn.run(["KEYS", pattern]).arrayValue ?? []).map(\.displayText)
        continuation.yield(.header(PluginStreamHeader(
            columns: Self.keyBrowseColumns,
            columnTypeNames: Self.keyBrowseColumnTypeNames,
            estimatedRowCount: keys.count
        )))
        for start in stride(from: 0, to: keys.count, by: Self.keySummaryBatchSize) {
            try Task.checkCancellation()
            let batch = Array(keys[start ..< min(start + Self.keySummaryBatchSize, keys.count)])
            let rows = try await buildKeySummaryRows(keys: batch, connection: conn, stringByteLimit: nil)
            if !rows.isEmpty {
                _ = await PluginRowStream.deliver(.rows(rows), to: continuation)
            }
        }
        continuation.finish()
    }

    // MARK: - Query Building

    func buildBrowseQuery(
        table: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        let builder = RedisQueryBuilder()
        return builder.buildBaseQuery(
            namespace: "", database: RedisDatabaseIndex.parse(table), sortColumns: sortColumns,
            columns: columns, limit: limit, offset: offset
        )
    }

    func buildFilteredQuery(
        table: String,
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        let builder = RedisQueryBuilder()
        guard builder.honors(filters, logicMode: logicMode) else { return nil }
        return builder.buildFilteredQuery(
            namespace: "", database: RedisDatabaseIndex.parse(table), filters: filters,
            logicMode: logicMode, limit: limit, offset: offset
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
        let changes = changes.map { Self.leavingLengthToTheServer($0, columns: columns) }
        if let refusal = PluginRowWriteRefusal.columnDefaultsUnsupported(in: changes) { throw refusal }
        let partitioned = redisConnection?.partitionsKeyspace == true
        let generator = RedisStatementGenerator(
            namespaceName: table,
            columns: columns,
            deleteBatching: partitioned ? .perHashSlot : .singleCommand,
            keepsTTLOnSet: RedisStatementGenerator.serverKeepsTTLOnSet(version: redisConnection?.serverVersion()),
            partitionsKeyspace: partitioned,
            stagingToken: { [weak self] in self?.issueStagingToken() ?? UUID().uuidString.lowercased() },
            shownLoss: { [shownValues] in shownValues.loss(of: $0, typeName: $1) }
        )
        let writes = try generator.generateRowWrites(
            from: changes, insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices
        )
        guard let conn = redisConnection, conn.supportsDatabaseSelection else { return writes }
        return RedisDatabaseTarget.addressing(
            writes,
            toDatabase: RedisDatabaseIndex.parse(table),
            from: conn.homeDatabase(),
            insideTransaction: conn.supportsTransactions
        )
    }

    // The app leaves a new row's Length to the server as a default, and Redis works it out from the value.
    private static func leavingLengthToTheServer(_ change: PluginRowChange, columns: [String]) -> PluginRowChange {
        guard change.type == .insert, let index = columns.firstIndex(of: "Length") else { return change }
        var written = change
        written.defaultColumns?.remove(index)
        return written
    }
}
