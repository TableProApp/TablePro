import Foundation
import os
import TableProPluginKit
import TableProTrinoCore

final class TrinoPluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    let config: DriverConnectionConfig
    let flavor: TrinoServerFlavor
    let session: TrinoSessionState
    private let lock = NSLock()
    private var _client: TrinoStatementClient?
    private var _serverVersion: String?
    private var _reportedVersion: String?
    private var _heartbeat = TrinoHeartbeat.repeatLastPage
    private var _columnTypes: [String: [String: String]] = [:]

    static let logger = Logger(subsystem: "com.TablePro", category: "TrinoPluginDriver")

    // PluginKit's parameter binder calls back into `execute(query:)`, so the host's split reaches it through the task.
    @TaskLocal private static var hostSplit = false

    init(config: DriverConnectionConfig) {
        self.config = config
        self.flavor = TrinoServerFlavor(driverVariant: config.additionalFields["driverVariant"])
        self.session = TrinoSessionState(
            catalog: config.database.isEmpty ? nil : config.database,
            schema: Self.trimmedField(config.additionalFields["trinoSchema"])
        )
    }

    var capabilities: PluginCapabilities {
        [
            .multiSchema, .cancelQuery, .materializedViews, .dataCompare, .rowWrites, .cellExpressions, .uuidCellText,
            .columnDefaultMarks,
        ]
    }

    func cacheColumnTypes(_ types: [String: String], key: String) {
        lock.withLock { _columnTypes[key] = types }
    }

    func cachedColumnTypes(key: String) -> [String: String] {
        lock.withLock { _columnTypes[key] } ?? [:]
    }

    var supportsSchemas: Bool { true }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { session.schema }
    var serverVersion: String? { lock.withLock { _serverVersion } }

    var serverIdentity: PluginServerIdentity? {
        lock.withLock {
            guard _serverVersion != nil else { return nil }
            let release = _reportedVersion.flatMap(TrinoServerFlavor.release(fromVersion:))
            return PluginServerIdentity(
                product: flavor.productName,
                version: release,
                report: _reportedVersion == release ? nil : _reportedVersion
            )
        }
    }

    var client: TrinoStatementClient? {
        lock.withLock { _client }
    }

    func connect() async throws {
        let clientConfig = try Self.makeClientConfig(config, flavor: flavor)
        let transport = URLSessionTrinoTransport(tls: clientConfig.tls)
        let connectTimeoutMilliseconds = PluginConnectTimeout.milliseconds(
            in: config.additionalFields,
            default: clientConfig.requestTimeoutSeconds * 1_000
        )
        let deadline = PluginConnectDeadline(milliseconds: connectTimeoutMilliseconds)
        let client = TrinoStatementClient(
            transport: transport,
            config: clientConfig,
            session: session,
            requestTimeout: { deadline.remainingSeconds() }
        )
        lock.withLock { _client = client }

        let result: TrinoResultSet
        do {
            result = try await client.execute(flavor.connectStatement)
        } catch let error as TrinoError {
            lock.withLock {
                if _client === client { _client = nil }
            }
            throw error.connectionFailure
        }
        let queryClient = TrinoStatementClient(transport: transport, config: clientConfig, session: session)
        let adopted = lock.withLock { () -> Bool in
            guard _client === client else { return false }
            _client = queryClient
            return true
        }
        guard adopted else { throw TrinoError.cancelled }
        let versionResult = flavor.versionStatement == flavor.connectStatement
            ? result
            : try? await client.execute(flavor.versionStatement)
        let product = flavor.productName
        if case .text(let version)? = versionResult?.rows.first?.first {
            lock.withLock {
                _serverVersion = "\(product) \(version)"
                _reportedVersion = version
                _heartbeat = TrinoHeartbeat(flavor: flavor, version: version)
            }
        } else {
            lock.withLock { _serverVersion = product }
        }
    }

    func disconnect() {
        lock.withLock { _client = nil }
    }

    func ping() async throws {
        _ = try await execute(query: "SELECT 1")
    }

    func cancelQuery() throws {
        client?.cancel()
    }

    func execute(query: String) async throws -> PluginQueryResult {
        guard let client else { throw TrinoError.notConnected }
        let start = Date()

        let statements = TrinoStatementSplitter.statements(in: query, hostSplit: Self.hostSplit)
        guard !statements.isEmpty else {
            return pluginResult(TrinoResultSet(columns: [], rows: []), executionTime: 0)
        }
        var last = TrinoResultSet(columns: [], rows: [])
        for statement in statements {
            last = try await client.execute(statement)
        }
        return pluginResult(last, executionTime: Date().timeIntervalSince(start))
    }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        try await Self.$hostSplit.withValue(context.hostSplit) {
            try await execute(query: query)
        }
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        if context.resultByteLimit != nil, context.hostSplit {
            let statement = try boundStatement(query, parameters: parameters ?? [], context: context)
            let result = try await boundedQueryFromStream(query: statement, rowCap: rowCap, context: context)
            guard result.columns.isEmpty else { return result }
            return pluginResult(TrinoResultSet(columns: [], rows: []), executionTime: result.executionTime)
        }
        return try await PluginParameterBinder.withHostContext(context) {
            try await Self.$hostSplit.withValue(context.hostSplit) {
                try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
            }
        }
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await PluginParameterBinder.withHostContext(context) {
            try await Self.$hostSplit.withValue(context.hostSplit) {
                try await executeParameterized(query: query, parameters: parameters)
            }
        }
    }

    // The text PluginKit's `executeParameterized` sends; Trino strings take no backslash escapes, so none by default.
    private func boundStatement(
        _ query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) throws -> String {
        guard !parameters.isEmpty else { return query }
        let kinds = context.parameterKinds
        return try PluginParameterBinder.bind(
            query,
            literals: parameters.enumerated().map { index, value in
                sqlLiteral(for: value, kind: kinds.flatMap { $0.indices.contains(index) ? $0[index] : nil })
            },
            style: parameterStyle,
            features: context.lexicalFeatures ?? []
        )
    }

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        try await boundedQueryFromStream(query: query, rowCap: rowCap)
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        stream(TrinoStatementSplitter.statements(in: query, hostSplit: false).last ?? query)
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        stream(TrinoStatementSplitter.statements(in: query, hostSplit: context.hostSplit).last ?? query)
    }

    private func stream(_ statement: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginRowStream.makeBounded { continuation, abort in
            let driver = self
            let streamTask = Task {
                guard let client = driver.client else {
                    continuation.finish(throwing: TrinoError.notConnected)
                    return
                }
                do {
                    var headerSent = false
                    try await client.executeStreamed(
                        statement,
                        heartbeat: driver.heartbeat,
                        onColumns: { columns in
                            let header = PluginStreamHeader(
                                columns: columns.map(\.name),
                                columnTypeNames: columns.map(\.typeName)
                            )
                            guard await PluginRowStream.deliver(.header(header), to: continuation) else {
                                throw CancellationError()
                            }
                            headerSent = true
                        },
                        onPage: { page, keepAlive in
                            let rows = PluginStreamElement.rows(page.map { row in row.map(Self.cellValue) })
                            let delivered = try await PluginRowStream.deliver(
                                rows,
                                to: continuation,
                                keepingAliveEvery: Self.heartbeatInterval,
                                keepAlive
                            )
                            guard delivered else { throw CancellationError() }
                        }
                    )
                    if !headerSent {
                        _ = await PluginRowStream.deliver(.header(PluginStreamHeader(columns: [], columnTypeNames: [])), to: continuation)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { streamTask.cancel() }
        }
    }

    private var heartbeat: TrinoHeartbeat {
        lock.withLock { _heartbeat }
    }

    // The official client's interval: a coordinator abandons a query after query.client.timeout, 5 minutes by default.
    private static let heartbeatInterval: TimeInterval = 30

    private func pluginResult(_ result: TrinoResultSet, executionTime: TimeInterval) -> PluginQueryResult {
        guard !result.columns.isEmpty else {
            let message = Self.statusMessage(for: result)
            return PluginQueryResult(
                columns: ["status"],
                columnTypeNames: ["varchar"],
                rows: [[.text(message)]],
                rowsAffected: result.updateCount ?? 0,
                executionTime: executionTime,
                statusMessage: message
            )
        }
        return PluginQueryResult(
            columns: result.columns.map(\.name),
            columnTypeNames: result.columns.map(\.typeName),
            rows: result.rows.map { row in row.map(Self.cellValue) },
            rowsAffected: result.updateCount ?? 0,
            executionTime: executionTime
        )
    }

    static func cellValue(_ value: TrinoValue) -> PluginCellValue {
        switch value {
        case .null:
            return .null
        case .text(let text):
            return .text(text)
        case .bytes(let bytes):
            return .bytes(Data(bytes))
        }
    }

    private static func statusMessage(for result: TrinoResultSet) -> String {
        guard let updateType = result.updateType, !updateType.isEmpty else {
            return String(localized: "Statement executed")
        }
        guard let count = result.updateCount else {
            return updateType
        }
        return String(format: String(localized: "%1$@: %2$lld rows"), updateType, Int64(count))
    }

    private static func makeClientConfig(
        _ config: DriverConnectionConfig,
        flavor: TrinoServerFlavor
    ) throws -> TrinoClientConfig {
        let useTLS = config.ssl.isEnabled
        let port = config.port > 0 ? config.port : (useTLS ? 8_443 : 8_080)
        let clientConfig = TrinoClientConfig(
            host: config.host.isEmpty ? "localhost" : config.host,
            port: port,
            useTLS: useTLS,
            tls: try TrinoSSLMapping.tlsOptions(for: config.ssl, serverName: config.tunneledServerName),
            user: config.username,
            catalog: config.database.isEmpty ? nil : config.database,
            schema: trimmedField(config.additionalFields["trinoSchema"]),
            timeZone: trimmedField(config.additionalFields["trinoTimeZone"]),
            auth: resolveAuth(config),
            flavor: flavor
        )
        return clientConfig
    }

    private static func resolveAuth(_ config: DriverConnectionConfig) -> TrinoAuth {
        switch config.additionalFields["trinoAuthMethod"] {
        case "jwt":
            let token = config.additionalFields["trinoJwtToken"] ?? ""
            return token.isEmpty ? .none : .jwt(token: token)
        default:
            return config.password.isEmpty ? .none : .basic(password: config.password)
        }
    }

    private static func trimmedField(_ value: String?) -> String? {
        guard let value else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespaces)
        return trimmed.isEmpty ? nil : trimmed
    }
}
