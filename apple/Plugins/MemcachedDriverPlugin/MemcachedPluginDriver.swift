import Foundation
import NIOCore
import os
import TableProMemcachedCore
import TableProPluginKit

/// The text protocol has no command that lists keys. `lru_crawler metadump` (1.4.31 and later) walks every item,
/// so it lists them all; an older server, or one started with the crawler off, only offers `stats cachedump`,
/// which the server caps per slab class, so that list is a sample and the table says so.
final class MemcachedPluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    private static let logger = Logger(subsystem: "com.TablePro", category: "MemcachedPluginDriver")

    /// Keys one listing reads before it stops, so a cache holding millions of items cannot exhaust memory.
    static let listingLimit = 1_000_000
    private static let rowsPerStreamBatch = 1_000

    private let endpoint: MemcachedEndpoint
    private let tunneledServerName: String?
    private let lock = NSLock()
    private var connection: MemcachedConnection?
    private var _serverVersion: String?
    private var keySource: MemcachedKeySource = .metadump
    private var queryTimeout = 0
    private var shownExpiries: [String: MemcachedKnownExpiry] = [:]
    private var shownItems: [String: MemcachedLoadedItem] = [:]
    private var serverClockOffset: Int64 = 0
    private static let shownKeyLimit = 100_000

    init(config: DriverConnectionConfig) {
        tunneledServerName = config.tunneledServerName
        endpoint = MemcachedEndpoint(
            host: config.host,
            port: config.port,
            ssl: config.ssl,
            tlsServerName: config.tunneledServerName ?? config.host,
            username: config.username,
            password: config.password,
            connectTimeout: .seconds(10)
        )
    }

    var serverVersion: String? { lock.withLock { _serverVersion } }
    var serverIdentity: PluginServerIdentity? {
        lock.withLock { connection == nil ? nil : PluginServerIdentity(product: "Memcached", version: _serverVersion) }
    }
    var supportsTransactions: Bool { false }
    var capabilities: PluginCapabilities { [.columnDefaultMarks] }

    // A stopped request closes the channel, since the text protocol cannot skip its reply; the host then reconnects.
    var hasLostConnection: Bool { lock.withLock { connection }?.hasClosed ?? false }

    func beginTransaction() async throws {}
    func commitTransaction() async throws {}
    func rollbackTransaction() async throws {}

    func quoteIdentifier(_ name: String) -> String { name }
    func escapeStringLiteral(_ value: String) -> String { value }

    // MARK: - Connection

    func connect() async throws {
        // NIOSSL matches an address only against the peer it dialed, which behind a tunnel is the loopback forward.
        if endpoint.ssl.verifiesHostname, let name = tunneledServerName, Self.isIPAddress(name) {
            throw MemcachedError.refused(String(
                format: String(localized: """
                    Verify Identity through a tunnel checks the certificate against the server's host name, and %@ \
                    is an IP address. Enter the server's host name, or set SSL Mode to Verify CA.
                    """),
                name
            ))
        }
        let opened = MemcachedConnection(endpoint: endpoint)
        do {
            try await opened.open()
            await opened.setRequestTimeout(seconds: lock.withLock { queryTimeout })
            let version = try await Self.version(on: opened)
            let source = try await Self.keySource(on: opened)
            lock.withLock {
                connection = opened
                _serverVersion = version
                keySource = source
            }
        } catch {
            await opened.close()
            throw MemcachedError.wrap(error)
        }
    }

    func disconnect() {
        let existing = lock.withLock { () -> MemcachedConnection? in
            defer { connection = nil }
            return connection
        }
        guard let existing else { return }
        Task { await existing.close() }
    }

    func ping() async throws {
        _ = try await Self.version(on: try liveConnection())
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        lock.withLock { queryTimeout = seconds }
        await lock.withLock({ connection })?.setRequestTimeout(seconds: seconds)
    }

    private func liveConnection() throws -> MemcachedConnection {
        guard let connection = lock.withLock({ connection }) else { throw MemcachedError.notConnected }
        return connection
    }

    private static func isIPAddress(_ name: String) -> Bool {
        var v4 = in_addr()
        var v6 = in6_addr()
        return inet_pton(AF_INET, name, &v4) == 1 || inet_pton(AF_INET6, name, &v6) == 1
    }

    private static func version(on connection: MemcachedConnection) async throws -> String {
        guard case .status(let line) = try await connection.send(.version), line.hasPrefix("VERSION ") else {
            throw MemcachedError.unexpectedReply("version")
        }
        return String(line.dropFirst("VERSION ".count))
    }

    /// `stats settings` reports `lru_crawler yes` when the crawler runs. A server too old to report it has none.
    private static func keySource(on connection: MemcachedConnection) async throws -> MemcachedKeySource {
        guard case .lines(let lines, _) = try await connection.send(.stats(arguments: ["settings"])) else {
            return .cachedump
        }
        let crawler = MemcachedKeyListing.statPairs(lines).first { $0.name == "lru_crawler" }?.value
        return crawler == "yes" ? .metadump : .cachedump
    }

    // MARK: - Execution

    func execute(query: String) async throws -> PluginQueryResult {
        try await execute(query: query, bounds: nil)
    }

    private func execute(query: String, bounds: MemcachedReadBounds?) async throws -> PluginQueryResult {
        let started = Date()
        let statement = query.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            if statement.lowercased() == "select 1" {
                try await ping()
                return result(columns: ["ok"], types: ["Int32"], rows: [[.text("1")]], started: started)
            }
            if let message = MemcachedBrowseSpec.refusalMessage(statement) {
                throw MemcachedError.refused(message)
            }
            if let spec = MemcachedBrowseSpec.parse(statement) {
                return try await browse(spec, started: started, bounds: bounds)
            }
            return try await run(try MemcachedCommandParser.parse(statement), started: started, bounds: bounds)
        } catch {
            throw MemcachedError.wrap(error)
        }
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await execute(query: query)
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        guard let byteLimit = context.resultByteLimit else {
            return try await PluginParameterBinder.withHostContext(context) {
                try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
            }
        }
        let result = try await execute(query: query, bounds: MemcachedReadBounds(rowCap: rowCap, byteLimit: byteLimit))
        return PluginBoundedStream.trimmed(result, rowCap: rowCap, byteLimit: byteLimit)
    }

    private func run(_ command: MemcachedCommand, started: Date, bounds: MemcachedReadBounds?) async throws -> PluginQueryResult {
        let connection = try liveConnection()
        if case .metadump = command {
            // A metadump line is one short row, so a count bounds its bytes.
            let lineLimit = min(Self.listingLimit, bounds?.rowLimit ?? Self.listingLimit)
            return try await metadumpResult(command, lineLimit: lineLimit, started: started)
        }
        // `gat` touches each key it names, so only a plain `get` may stop before the last one.
        if let bounds, case .get(let keys, let withCAS) = command {
            var budget = PluginReadBudget(byteLimit: bounds.byteLimit)
            let rows = try await MemcachedBoundedRead.rows(
                of: keys, limit: bounds.rowLimit ?? .max, budget: &budget, size: Self.byteCount(of:)
            ) { batch in
                guard case .values(let read) = try await connection.send(.get(keys: Array(batch), withCAS: withCAS)) else {
                    return []
                }
                return read.map { Self.valueRow($0, withCAS: withCAS) }
            }
            return valuesResult(rows, withCAS: withCAS, started: started)
        }
        let reply = try await connection.send(command)
        if case .status(let line) = reply, let refusal = MemcachedCASRefusal(replyTo: command, status: line) {
            throw MemcachedError.compareAndSwap(refusal)
        }
        switch reply {
        case .values(let values):
            let withCAS: Bool
            switch command {
            case .get(_, let cas), .getAndTouch(_, _, let cas): withCAS = cas
            default: withCAS = false
            }
            return valuesResult(values.map { Self.valueRow($0, withCAS: withCAS) }, withCAS: withCAS, started: started)
        case .lines(let lines, _):
            let pairs = MemcachedKeyListing.statPairs(lines)
            guard pairs.count == lines.count else {
                let rows: [PluginRow] = lines.map { [.text($0)] }
                return result(columns: ["Line"], types: ["String"], rows: rows, started: started)
            }
            let rows: [PluginRow] = pairs.map { [.text($0.name), .text($0.value)] }
            return result(columns: ["Name", "Value"], types: ["String", "String"], rows: rows, started: started)
        case .status(let line):
            let affected = ["STORED", "DELETED", "TOUCHED", "OK"].contains(line) || UInt64(line) != nil ? 1 : 0
            return result(
                columns: ["Result"], types: ["String"], rows: [[.text(line)]], affected: affected, started: started
            )
        }
    }

    private static func valueRow(_ value: MemcachedValue, withCAS: Bool) -> PluginRow {
        var row: PluginRow = [.text(value.key), Self.cell(value.data), .text(String(value.flags))]
        if withCAS { row.append(PluginCellValue.fromOptional(value.unique.map(String.init))) }
        return row
    }

    private func valuesResult(_ rows: [PluginRow], withCAS: Bool, started: Date) -> PluginQueryResult {
        result(
            columns: ["Key", "Value", "Flags"] + (withCAS ? ["CAS"] : []),
            types: ["String", "String", "Int64"] + (withCAS ? ["Int64"] : []),
            rows: rows, started: started
        )
    }

    /// A metadump cannot share a connection with other commands, so it runs on its own.
    private func metadumpResult(
        _ command: MemcachedCommand, lineLimit: Int, started: Date
    ) async throws -> PluginQueryResult {
        let lines = try await withListingConnection { connection in
            guard case .lines(let lines, _) = try await connection.send(command, lineLimit: lineLimit) else {
                return [String]()
            }
            return lines
        }
        let rows: [PluginRow] = lines.compactMap(MemcachedKeyListing.metadumpEntry).map { entry in
            [
                .text(entry.key),
                PluginCellValue.fromOptional(entry.expiresAt.map(String.init)),
                PluginCellValue.fromOptional(entry.flags.map(String.init)),
            ]
        }
        return result(columns: ["Key", "Expires", "Flags"], types: ["String", "Int64", "Int64"], rows: rows, started: started)
    }

    // MARK: - Browsing

    private struct BrowsePage {
        let entries: [MemcachedKeyEntry]
        let serverTime: Int64
        // The listing stopped at `listingLimit`, so the page is drawn from part of the cache.
        let isCut: Bool
    }

    private func browse(
        _ spec: MemcachedBrowseSpec, started: Date, bounds: MemcachedReadBounds?
    ) async throws -> PluginQueryResult {
        let connection = try liveConnection()
        let page = try await browsePage(spec, on: connection)
        let rows: [PluginRow]
        if let bounds {
            // The listing is needed whole to sort and filter the keys, but the page's values are read a few at a time.
            var budget = PluginReadBudget(byteLimit: bounds.byteLimit)
            rows = try await MemcachedBoundedRead.rows(
                of: page.entries, limit: bounds.rowLimit ?? .max, budget: &budget, size: Self.byteCount(of:)
            ) { batch in
                let read = try await self.values(of: batch, on: connection)
                self.rememberLoadedItems(of: batch.map(\.key), values: read)
                return self.rows(of: batch, values: read, serverTime: page.serverTime)
            }
        } else {
            let keys = page.entries.map(\.key)
            let values = try await self.values(of: page.entries, on: connection)
            rememberLoadedItems(of: keys, values: values)
            rows = self.rows(of: page.entries, values: values, serverTime: page.serverTime)
        }
        return result(
            columns: MemcachedColumn.allCases.map(\.rawValue),
            types: MemcachedColumn.allCases.map(\.typeName),
            rows: rows, started: started
        )
    }

    private func browsePage(_ spec: MemcachedBrowseSpec, on connection: MemcachedConnection) async throws -> BrowsePage {
        let serverTime = try await Self.serverTime(on: connection)
        let listing = try await listKeys()
        let page = try spec.page(of: listing.entries.filter { !$0.isExpired(at: serverTime) })
        lock.withLock {
            serverClockOffset = MemcachedServerClock.offset(
                serverTime: serverTime, localTime: Int64(Date().timeIntervalSince1970)
            )
            if shownExpiries.count + page.count > Self.shownKeyLimit { shownExpiries.removeAll() }
            for entry in page { shownExpiries[entry.key] = MemcachedKnownExpiry(expiresAt: entry.expiresAt) }
        }
        return BrowsePage(entries: page, serverTime: serverTime, isCut: listing.isCut)
    }

    // `gets`, so each value comes with the unique a `cas` needs to write it back.
    private func values(
        of entries: some Collection<MemcachedKeyEntry>,
        on connection: MemcachedConnection
    ) async throws -> [String: MemcachedValue] {
        var values: [String: MemcachedValue] = [:]
        for keys in MemcachedValueBatches.split(entries) {
            try Task.checkCancellation()
            if case .values(let read) = try await connection.send(.get(keys: keys, withCAS: true)) {
                for value in read { values[value.key] = value }
            }
        }
        return values
    }

    // A key removed since the listing has no value and no row.
    private func rows(
        of entries: some Collection<MemcachedKeyEntry>,
        values: [String: MemcachedValue],
        serverTime: Int64
    ) -> [PluginRow] {
        entries.compactMap { entry in
            guard let value = values[entry.key] else { return nil }
            return [
                .text(entry.key),
                Self.cell(value.data),
                PluginCellValue.fromOptional(entry.secondsLeft(at: serverTime).map(String.init)),
                Self.flagsCell(value.flags),
            ]
        }
    }

    private func rememberLoadedItems(of keys: [String], values: [String: MemcachedValue]) {
        lock.withLock {
            if shownItems.count + keys.count > Self.shownKeyLimit { shownItems.removeAll() }
            for key in keys {
                shownItems[key] = values[key].flatMap { value in
                    value.unique.map {
                        MemcachedLoadedItem(unique: $0, flags: Self.flagsCell(value.flags), value: Self.cell(value.data))
                    }
                }
            }
        }
    }

    private func listKeys() async throws -> (entries: [MemcachedKeyEntry], isCut: Bool) {
        if lock.withLock({ keySource }) == .metadump {
            do {
                return try await withListingConnection { connection in
                    let reply = try await connection.send(.metadump(selector: "all"), lineLimit: Self.listingLimit)
                    guard case .lines(let lines, let truncated) = reply else { return ([], false) }
                    return (lines.compactMap(MemcachedKeyListing.metadumpEntry), truncated)
                }
            } catch let error as MemcachedServerError where error.kind != .busy && !error.needsAuthentication {
                Self.logger.info("metadump refused, listing with cachedump")
                lock.withLock { keySource = .cachedump }
            }
        }
        return try await cachedumpKeys()
    }

    private func cachedumpKeys() async throws -> (entries: [MemcachedKeyEntry], isCut: Bool) {
        let connection = try liveConnection()
        guard case .lines(let itemStats, _) = try await connection.send(.stats(arguments: ["items"])) else { return ([], false) }
        var entries: [MemcachedKeyEntry] = []
        for slab in MemcachedKeyListing.slabClasses(fromItemStats: itemStats) {
            try Task.checkCancellation()
            let reply = try await connection.send(.stats(arguments: ["cachedump", String(slab), "0"]))
            guard case .lines(let lines, _) = reply else { continue }
            entries += lines.compactMap(MemcachedKeyListing.cachedumpEntry)
            if entries.count >= Self.listingLimit { return (Array(entries.prefix(Self.listingLimit)), true) }
        }
        return (entries, false)
    }

    // MARK: - Streaming

    // An export reads every key, so its values are read and sent a batch at a time on a connection of their own, and
    // stopping closes that connection, never the session's.
    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let statement = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let spec = MemcachedBrowseSpec.refusalMessage(statement) == nil ? MemcachedBrowseSpec.parse(statement) : nil
        return PluginRowStream.makeBounded { continuation, abort in
            let task = Task {
                do {
                    if let spec {
                        try await self.streamBrowse(spec, into: continuation)
                    } else {
                        let result = try await self.execute(query: query)
                        var header = PluginStreamHeader(columns: result.columns, columnTypeNames: result.columnTypeNames)
                        if result.isTruncated { header.rowLimit = result.rows.count }
                        continuation.yield(.header(header))
                        if !result.rows.isEmpty { continuation.yield(.rows(result.rows)) }
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: MemcachedError.wrap(error))
                }
            }
            abort.onAbort { task.cancel() }
        }
    }

    private func streamBrowse(
        _ spec: MemcachedBrowseSpec,
        into continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        let page = try await browsePage(spec, on: try liveConnection())
        var header = PluginStreamHeader(
            columns: MemcachedColumn.allCases.map(\.rawValue),
            columnTypeNames: MemcachedColumn.allCases.map(\.typeName)
        )
        if page.isCut { header.rowLimit = page.entries.count }
        continuation.yield(.header(header))
        try await withListingConnection { connection in
            var start = page.entries.startIndex
            while start < page.entries.endIndex {
                try Task.checkCancellation()
                let end = min(start + Self.rowsPerStreamBatch, page.entries.endIndex)
                let batch = page.entries[start ..< end]
                let values = try await self.values(of: batch, on: connection)
                let rows = self.rows(of: batch, values: values, serverTime: page.serverTime)
                if !rows.isEmpty { _ = await PluginRowStream.deliver(.rows(rows), to: continuation) }
                start = end
            }
        }
    }

    /// Opens a connection for one listing and closes it after, even when the listing stopped early with the rest
    /// of the reply still on the wire.
    private func withListingConnection<T: Sendable>(
        _ body: (MemcachedConnection) async throws -> T
    ) async throws -> T {
        let listing = MemcachedConnection(endpoint: endpoint)
        do {
            try await listing.open()
            await listing.setRequestTimeout(seconds: lock.withLock { queryTimeout })
            let value = try await body(listing)
            await listing.close()
            return value
        } catch {
            await listing.close()
            throw error
        }
    }

    private static func serverTime(on connection: MemcachedConnection) async throws -> Int64 {
        guard case .lines(let lines, _) = try await connection.send(.stats(arguments: [])),
              let time = MemcachedKeyListing.statPairs(lines).first(where: { $0.name == "time" }).flatMap({ Int64($0.value) })
        else { return Int64(Date().timeIntervalSince1970) }
        return time
    }

    private func stat(_ name: String) async throws -> String? {
        guard case .lines(let lines, _) = try await liveConnection().send(.stats(arguments: [])) else { return nil }
        return MemcachedKeyListing.statPairs(lines).first { $0.name == name }?.value
    }

    // MARK: - Schema

    func fetchDatabases() async throws -> [String] { [MemcachedPlugin.defaultGroupName] }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        let bytes = try await stat("bytes").flatMap { Int64($0) }
        return PluginDatabaseMetadata(name: database, tableCount: 1, sizeBytes: bytes)
    }

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        let count = try await stat("curr_items").flatMap { Int($0) }
        return [PluginTableInfo(
            name: MemcachedPlugin.keysTable, type: "TABLE", rowCount: count, comment: listingComment
        )]
    }

    private var listingComment: String {
        switch lock.withLock({ keySource }) {
        case .metadump:
            return String(localized: "Keys listed with lru_crawler metadump")
        case .cachedump:
            return String(localized: "Keys listed with stats cachedump, which returns a capped sample per slab class")
        }
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        [
            PluginColumnInfo(name: "Key", dataType: "String", isNullable: false, isPrimaryKey: true),
            PluginColumnInfo(name: "Value", dataType: "String", isNullable: true),
            PluginColumnInfo(name: "TTL", dataType: "Int64", isNullable: true),
            PluginColumnInfo(name: "Flags", dataType: "Int64", isNullable: false),
        ]
    }

    var fetchesAllColumnsInOneRequest: Bool { true }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        [MemcachedPlugin.keysTable: try await fetchColumns(table: MemcachedPlugin.keysTable, schema: schema)]
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] { [] }
    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] { [] }

    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? {
        try await stat("curr_items").flatMap { Int($0) }
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        "// Memcached keys\n// \(listingComment)\n// Use 'get <key>' to read a value"
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        throw MemcachedError.refused(String(localized: "Memcached has no views"))
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        let count = try await stat("curr_items").flatMap { Int64($0) }
        return PluginTableMetadata(tableName: table, rowCount: count, comment: listingComment)
    }

    // MARK: - Grid

    func buildBrowseQuery(
        table: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        MemcachedBrowseSpec(limit: limit, offset: offset, ascending: Self.ascending(sortColumns)).statement
    }

    func buildFilteredQuery(
        table: String,
        schema: String?,
        queryFilters filters: [PluginQueryFilter],
        logicMode: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int,
        columnKinds: [String: PluginColumnKind]
    ) -> String? {
        do {
            var conditions: [MemcachedBrowseSpec.KeyCondition] = []
            for filter in filters {
                conditions.append(try MemcachedBrowseSpec.condition(
                    column: filter.column, op: filter.op, value: filter.value, isCaseSensitive: filter.isCaseSensitive
                ))
            }
            return MemcachedBrowseSpec(
                limit: limit, offset: offset, ascending: Self.ascending(sortColumns),
                conditions: conditions, matchesAll: logicMode.lowercased() != "or"
            ).statement
        } catch {
            return MemcachedBrowseSpec.refusalStatement(MemcachedError.filter(error).pluginErrorMessage)
        }
    }

    private static func ascending(_ sortColumns: [(columnIndex: Int, ascending: Bool)]) -> Bool {
        sortColumns.first { $0.columnIndex == 0 }?.ascending ?? true
    }

    func defaultExportQuery(table: String) -> String? {
        MemcachedBrowseSpec(limit: Self.listingLimit, offset: 0, ascending: true).statement
    }

    func truncateTableStatements(table: String, schema: String?, cascade: Bool) -> [String]? {
        ["flush_all"]
    }

    func dropObjectStatement(name: String, objectType: String, schema: String?, cascade: Bool) -> String? { nil }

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
        if let refusal = PluginRowWriteRefusal.columnDefaultsUnsupported(in: changes) { throw refusal }
        let (offset, expiries, items) = lock.withLock { (serverClockOffset, shownExpiries, shownItems) }
        let generator = MemcachedStatementGenerator(
            columns: columns,
            now: { MemcachedServerClock.serverTime(localTime: Int64(Date().timeIntervalSince1970), offset: offset) },
            knownExpiry: { expiries[$0] },
            loadedItem: { items[$0] }
        )
        return try generator.generateRowWrites(
            from: changes,
            insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices,
            insertedRowIndices: insertedRowIndices
        )
    }

    // MARK: - Helpers

    // String(data:encoding:) drops a leading byte order mark, and a save that carries the value forward would too.
    private static func cell(_ data: Data) -> PluginCellValue {
        let text = String(decoding: data, as: UTF8.self) // swiftlint:disable:this optional_data_string_conversion
        return text.utf8.elementsEqual(data) ? .text(text) : .bytes(data)
    }

    private static func flagsCell(_ flags: UInt32) -> PluginCellValue {
        .text(String(flags))
    }

    // Measured as PluginReadBudget measures a row, so a read stops at the row the host's trim keeps last.
    private static func byteCount(of row: PluginRow) -> Int {
        row.reduce(0) { total, cell in
            switch cell {
            case .null: return total
            case .text(let text): return total + text.utf8.count
            case .bytes(let data): return total + data.count
            }
        }
    }

    private func result(
        columns: [String], types: [String], rows: [PluginRow], affected: Int = 0, started: Date
    ) -> PluginQueryResult {
        PluginQueryResult(
            columns: columns,
            columnTypeNames: types,
            rows: rows,
            rowsAffected: affected,
            executionTime: Date().timeIntervalSince(started)
        )
    }
}

// One row past the host's cap tells a cut result from one that ended there.
private struct MemcachedReadBounds {
    let rowLimit: Int?
    let byteLimit: Int

    init(rowCap: Int?, byteLimit: Int) {
        rowLimit = rowCap.flatMap { $0 > 0 ? min($0, Int.max - 1) + 1 : nil }
        self.byteLimit = byteLimit
    }
}

extension PluginReadBudget: @retroactive MemcachedReadBudget {}
