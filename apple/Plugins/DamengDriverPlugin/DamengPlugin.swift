import CDameng
import Foundation
import os
import TableProDamengCore
import TableProPluginKit
import TableProSQLGrammar
import TableProSQLQuoting

final class DamengPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Dameng Driver"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Dameng DM8 support via a native wire driver"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "Dameng"

    static let supportsRenameTable = true
    static let supportsRenameView = false
    static let databaseDisplayName = "Dameng DM8"
    static let iconName = "cylinder"
    static let defaultPort = 5_236
    static let isDownloadable = true
    static let urlSchemes = ["dm"]
    static let brandColorHex = "#C60018"
    static let supportsSSL = true
    static let supportsDatabaseSwitching = false
    static let supportsSchemaSwitching = true
    static let schemaSwitchScopesUnqualifiedNames = true
    static let supportsRoutines = true
    static let supportsDatabaseTriggerBrowse = true
    static let supportsTriggers = true
    static let supportsTriggerEditing = true
    static let supportsCheckConstraints = true
    static let supportsCheckConstraintEditing = true
    static let defaultSchemaName = ""
    static let containerEntityName = "Schema"
    static let postConnectActions: [PostConnectAction] = [.selectSchemaFromLastSession]
    static let explainVariants = [
        ExplainVariant(id: "plan", label: "Plan", sqlPrefix: "EXPLAIN", format: .damengText)
    ]
    static let databaseGroupingStrategy: GroupingStrategy = .hierarchicalSchema
    static let pathFieldRole: PathFieldRole = .database
    static let systemSchemaNames = DamengSystemSchemas.listed
    static let supportsCascadeDrop = true
    static let supportsDropSchema = true
    static let supportsForeignKeyDisable = false
    static let supportsRenameColumn = true
    static let columnTypesByCategory: [String: [String]] = [
        "Integer": ["TINYINT", "SMALLINT", "INT", "INTEGER", "BIGINT", "BYTE"],
        "Float": ["REAL", "FLOAT", "DOUBLE", "DOUBLE PRECISION", "DEC", "DECIMAL", "NUMERIC", "NUMBER"],
        "String": ["CHAR", "CHARACTER", "NCHAR", "VARCHAR", "VARCHAR2", "NVARCHAR", "TEXT", "LONGVARCHAR", "CLOB"],
        "Date": [
            "DATE", "TIME", "TIME WITH TIME ZONE", "DATETIME", "DATETIME WITH TIME ZONE", "TIMESTAMP",
            "TIMESTAMP WITH TIME ZONE", "TIMESTAMP WITH LOCAL TIME ZONE",
            "INTERVAL YEAR TO MONTH", "INTERVAL DAY TO SECOND"
        ],
        "Binary": ["BINARY", "VARBINARY", "RAW", "BLOB", "IMAGE", "LONGVARBINARY", "BFILE"],
        "Boolean": ["BIT"],
        "Other": ["ROWID"]
    ]
    static let statementCompletions = [
        CompletionEntry(label: "SELECT", insertText: "SELECT"),
        CompletionEntry(label: "SELECT DISTINCT", insertText: "SELECT DISTINCT"),
        CompletionEntry(label: "INSERT INTO", insertText: "INSERT INTO"),
        CompletionEntry(label: "UPDATE", insertText: "UPDATE"),
        CompletionEntry(label: "DELETE FROM", insertText: "DELETE FROM"),
        CompletionEntry(label: "MERGE INTO", insertText: "MERGE INTO"),
        CompletionEntry(label: "CREATE TABLE", insertText: "CREATE TABLE"),
        CompletionEntry(label: "CREATE OR REPLACE VIEW", insertText: "CREATE OR REPLACE VIEW"),
        CompletionEntry(label: "CREATE SCHEMA", insertText: "CREATE SCHEMA"),
        CompletionEntry(label: "ALTER TABLE", insertText: "ALTER TABLE"),
        CompletionEntry(label: "DROP TABLE", insertText: "DROP TABLE"),
        CompletionEntry(label: "DROP SCHEMA", insertText: "DROP SCHEMA"),
        CompletionEntry(label: "SET SCHEMA", insertText: "SET SCHEMA"),
        CompletionEntry(label: "EXPLAIN", insertText: "EXPLAIN"),
        CompletionEntry(label: "WHERE", insertText: "WHERE"),
        CompletionEntry(label: "GROUP BY", insertText: "GROUP BY"),
        CompletionEntry(label: "ORDER BY", insertText: "ORDER BY"),
        CompletionEntry(label: "FETCH FIRST", insertText: "FETCH FIRST"),
        CompletionEntry(label: "JOIN", insertText: "JOIN"),
        CompletionEntry(label: "LEFT JOIN", insertText: "LEFT JOIN"),
        CompletionEntry(label: "UNION ALL", insertText: "UNION ALL"),
        CompletionEntry(label: "WITH", insertText: "WITH"),
        CompletionEntry(label: "CONNECT BY", insertText: "CONNECT BY"),
        CompletionEntry(label: "START WITH", insertText: "START WITH"),
        CompletionEntry(label: "PARTITION BY", insertText: "PARTITION BY")
    ]
    static let sqlDialect: SQLDialectDescriptor? = SQLDialectDescriptor(
        identifierQuote: "\"",
        keywords: [
            "SELECT", "FROM", "WHERE", "JOIN", "INNER", "LEFT", "RIGHT", "OUTER", "CROSS", "FULL",
            "ON", "USING", "AND", "OR", "NOT", "IN", "LIKE", "BETWEEN", "AS", "ORDER", "BY", "GROUP",
            "HAVING", "LIMIT", "OFFSET", "FETCH", "FIRST", "ROWS", "ONLY", "INSERT", "INTO", "VALUES",
            "UPDATE", "SET", "DELETE", "MERGE", "CREATE", "ALTER", "DROP", "TABLE", "INDEX", "VIEW",
            "SCHEMA", "PRIMARY", "KEY", "FOREIGN", "REFERENCES", "UNIQUE", "CONSTRAINT", "ADD", "MODIFY",
            "COLUMN", "RENAME", "NULL", "IS", "ASC", "DESC", "DISTINCT", "ALL", "ANY", "SOME",
            "IDENTITY", "SEQUENCE", "SYNONYM", "GRANT", "REVOKE", "TRIGGER", "PROCEDURE", "CASE", "WHEN",
            "THEN", "ELSE", "END", "UNION", "INTERSECT", "MINUS", "DECLARE", "BEGIN", "COMMIT", "ROLLBACK",
            "SAVEPOINT", "EXECUTE", "IMMEDIATE", "OVER", "PARTITION", "ROW_NUMBER", "RANK", "DENSE_RANK",
            "CONNECT", "LEVEL", "START", "WITH", "PRIOR", "ROWNUM", "ROWID", "DUAL"
        ],
        functions: [
            "COUNT", "SUM", "AVG", "MAX", "MIN", "LISTAGG", "CONCAT", "SUBSTR", "INSTR", "LENGTH", "LOWER",
            "UPPER", "TRIM", "LTRIM", "RTRIM", "REPLACE", "LPAD", "RPAD", "SYSDATE", "CURRENT_DATE",
            "CURRENT_TIMESTAMP", "ADD_MONTHS", "MONTHS_BETWEEN", "LAST_DAY", "EXTRACT", "TO_DATE", "TO_CHAR",
            "TO_NUMBER", "TO_TIMESTAMP", "TRUNC", "ROUND", "CEIL", "FLOOR", "ABS", "POWER", "SQRT", "MOD",
            "NVL", "NVL2", "COALESCE", "NULLIF", "GREATEST", "LEAST", "CAST", "USER"
        ],
        dataTypes: Set(columnTypesByCategory.values.flatMap { $0 }),
        tableOptions: ["TABLESPACE", "STORAGE", "PCTFREE", "INITRANS"],
        regexSyntax: .regexpLike,
        booleanLiteralStyle: .numeric,
        likeEscapeStyle: .explicit,
        paginationStyle: .offsetFetch,
        offsetFetchOrderBy: "",
        autoLimitStyle: .fetchFirst,
        caseSensitivityStyle: .caseFoldFunction,
        textCastTypeName: nil,
        functionNamesAreCaseInsensitive: true,
        typeNamesAreCaseInsensitive: true
    )

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        DamengPluginDriver(config: config)
    }
}

final class DamengPluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    // Guarded: a reconnect runs from any statement's task, not only from connect and disconnect.
    struct SessionState {
        var activeSchema: String?
        var textEscaping: DamengTextEscaping = .unknown
        // A driver that never reached the server has nothing to reconnect to, so a closed connection there is the
        // connect failing rather than a session to rebuild.
        var hasConnectedBefore = false
        // The session the app's transaction began on (`DamengConnection.openSession`).
        var transactionSession: UInt64?
        // GTT rows, session settings and package state live only in the session, so once anything but a read ran, a
        // read replayed on a rebuilt session could answer differently.
        var ranBeyondReads = false
        // A statement may have written rows of a temporary table whose rows last for the session.
        var holdsSessionRows = false
        var banner: String?
        var serverVersionText: String?
        var serverOutput: [String] = []
        var serverOutputTruncated = false
    }

    static let serverOutputLineLimit = 10_000
    static let createdWithCompilationErrors: Int32 = 125

    let config: DriverConnectionConfig
    let connection = DamengConnection()
    let connectTimeout: DamengConnectTimeout
    let principalState = OSAllocatedUnfairLock(initialState: DamengPrincipalState())

    let sessionLock = NSLock()
    var sessionState = SessionState()
    let codeCatalog = SQLSessionCodeCatalogCache()
    static let codeCatalogQuery = SQLSessionCodeCatalog.query(
        forDatabaseTypeId: "Dameng", systemSchemas: DamengSystemSchemas.listed
    )
    static let codeCatalogMarkerQuery = SQLSessionCodeCatalog.markerQuery(
        forDatabaseTypeId: "Dameng", systemSchemas: DamengSystemSchemas.listed
    )

    // Concurrent callers await one rebuild: each starting its own would retire the connection the previous one adopted.
    var reconnectInFlight: Task<Void, any Error>?
    var reconnectGeneration: UInt64 = 0

    var activeSchema: String? {
        get { sessionLock.withLock { sessionState.activeSchema } }
        set { sessionLock.withLock { sessionState.activeSchema = newValue } }
    }

    var textEscaping: DamengTextEscaping {
        get { sessionLock.withLock { sessionState.textEscaping } }
        set { sessionLock.withLock { sessionState.textEscaping = newValue } }
    }

    var hasConnectedBefore: Bool {
        get { sessionLock.withLock { sessionState.hasConnectedBefore } }
        set { sessionLock.withLock { sessionState.hasConnectedBefore = newValue } }
    }

    // Lost once its session closed or was replaced: the server rolled it back, and it stays reported until its owner
    // ends it, so a write meant for it never lands outside it.
    var transactionHold: DamengTransactionHold {
        guard let owner = sessionLock.withLock({ sessionState.transactionSession }) else { return .none }
        return connection.openSession == owner ? .open : .lost
    }

    func forgetTransaction() {
        sessionLock.withLock { sessionState.transactionSession = nil }
    }

    func noteStatementRan(replay: DamengReplayPolicy, reach: SQLCodeReach = .none) {
        guard replay == .reportFailure || reach.writesSessionRows else { return }
        sessionLock.withLock {
            if replay == .reportFailure { sessionState.ranBeyondReads = true }
            if reach.writesSessionRows { sessionState.holdsSessionRows = true }
        }
    }

    // The rows are gone with the session, so a host that replaces this driver has to say so.
    var sessionHeldState: PluginSessionHeldState {
        sessionLock.withLock { sessionState.holdsSessionRows ? .temporaryTableRows : [] }
    }

    // `ranBeyondReads` stays: the driver's own rebuild runs no startup command.
    func startupCommandsFinished() {
        sessionLock.withLock { sessionState.holdsSessionRows = false }
    }

    // A session rebuilt under the user without a word must not have held anything the new one lacks.
    var mayRebuildUnnoticed: Bool {
        hasConnectedBefore && transactionHold != .open
            && sessionLock.withLock { !sessionState.ranBeyondReads && !sessionState.holdsSessionRows }
    }

    func mayReplay(_ error: DamengError, policy: DamengReplayPolicy) -> Bool {
        policy == .replayable
            && error.closedConnection
            && !error.isTimeout
            && mayRebuildUnnoticed
    }

    var capabilities: PluginCapabilities {
        [
            .parameterizedQueries, .transactions, .alterTableDDL, .multiSchema, .schemaCompare, .dataCompare,
            .rowWrites, .cellExpressions, .columnDefaultMarks, .userManagement,
        ]
    }

    var hasLostConnection: Bool {
        let isOpen = connection.isOpen
        return sessionLock.withLock {
            DamengConnectionLoss.isLost(
                isOpen: isOpen,
                hasConnected: sessionState.hasConnectedBefore,
                isRebuilding: reconnectInFlight != nil
            )
        }
    }

    var supportsSchemas: Bool { true }
    var supportsTransactions: Bool { true }
    var currentSchema: String? { activeSchema }
    var serverVersion: String? { sessionLock.withLock { sessionState.banner } }

    var serverIdentity: PluginServerIdentity? {
        let state = sessionLock.withLock { sessionState }
        guard state.hasConnectedBefore else { return nil }
        return PluginServerIdentity(
            product: "Dameng DM8",
            version: state.serverVersionText.flatMap(DamengServerRelease.version(fromServerVersion:)),
            report: state.serverVersionText ?? state.banner
        )
    }

    init(config: DriverConnectionConfig) {
        self.config = config
        connectTimeout = DamengConnectTimeout(additionalFields: config.additionalFields)
    }

    func connect() async throws {
        try await connection.connect(
            host: config.host,
            port: config.port,
            username: config.username,
            password: config.password,
            timeoutMilliseconds: connectTimeout.milliseconds,
            messageLanguage: Self.messageLanguage,
            sessionTimeZoneMinutes: Self.sessionTimeZoneMinutes,
            tls: try DamengTLSSettings(config.ssl, serverName: config.tunneledServerName)
        )
        await prepareSession()
        do {
            let initialSchema = config.database.trimmingCharacters(in: .whitespacesAndNewlines)
            if !initialSchema.isEmpty {
                try await applySchema(initialSchema)
            } else {
                try await readActiveSchema()
            }
        } catch {
            disconnect()
            throw error
        }
        hasConnectedBefore = true
    }

    // DM reads SQL literals and shows TIMESTAMP WITH LOCAL TIME ZONE values in the session's zone, as DM's own drivers
    // log in with the client's.
    static var sessionTimeZoneMinutes: Int32 {
        Int32(TimeZone.current.secondsFromGMT() / 60)
    }

    // Server messages follow the language the app runs in, as DM's own drivers follow the client's locale.
    static var messageLanguage: Int32 {
        let language = Bundle.main.preferredLocalizations.first ?? ""
        return language.hasPrefix("zh") ? Int32(TP_DM_LANGUAGE_CHINESE) : Int32(TP_DM_LANGUAGE_ENGLISH)
    }

    func prepareSession() async {
        sessionLock.withLock {
            sessionState.ranBeyondReads = false
            sessionState.holdsSessionRows = false
        }
        codeCatalog.forgetAll()
        textEscaping = await detectTextEscaping()
        // DBMS_OUTPUT.PUT_LINE sends nothing until the session enables it. A server without the package still sends
        // PRINT output, so a failure here is not the connection's.
        _ = try? await executeOnce(query: "CALL SYS.DBMS_OUTPUT.ENABLE(NULL)", parameters: [], rowCap: nil)
        await readServerRelease()
    }

    // Read again by every rebuilt session, since a failover can land on another build.
    func readServerRelease() async {
        let banner = (try? await scalarText("SELECT BANNER FROM SYS.V$VERSION WHERE ROWNUM = 1"))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let versionText = (try? await scalarText(DamengServerRelease.instanceQuery))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        sessionLock.withLock {
            sessionState.banner = banner
            sessionState.serverVersionText = versionText
        }
    }

    // A failed probe keeps the previous mode, because `.unknown` refuses every value holding a backslash. No `FROM DUAL`:
    // a bare `DUAL` resolves to a table a schema the session switched into could plant.
    func detectTextEscaping(action: UInt64? = nil) async -> DamengTextEscaping {
        guard let length = try? await scalarText("SELECT LENGTH('\\\\')", action: action) else {
            return textEscaping
        }
        switch length.trimmingCharacters(in: .whitespaces).prefix(1) {
        case "2": return .backslashLiteral
        case "1": return .backslashEscape
        default: return .unknown
        }
    }

    func disconnect() {
        cancelReconnect()
        connection.disconnect()
        activeSchema = nil
        sessionLock.withLock {
            sessionState.banner = nil
            sessionState.serverVersionText = nil
        }
        textEscaping = .unknown
        hasConnectedBefore = false
        forgetTransaction()
    }

    // A rebuild that outlived the caller would open a session after the user closed the connection.
    func cancelReconnect() {
        let inFlight = sessionLock.withLock { () -> Task<Void, any Error>? in
            let task = reconnectInFlight
            reconnectInFlight = nil
            return task
        }
        inFlight?.cancel()
    }

    func ping() async throws {
        try await connection.ping()
    }

    // Only sets a flag: the statement's own thread asks the server to stop it and keeps the session when it can.
    func cancelQuery() throws {
        connection.stop()
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        connection.applyQueryTimeout(seconds: seconds)
    }

    func sessionTransactionState() async -> PluginSessionTransactionState {
        guard hasConnectedBefore else { return .unknown }
        switch transactionHold {
        case .none: return .idle
        case .open: return .inTransaction
        case .lost: return .abortedTransaction
        }
    }

    func fetchServerOutput() async throws -> PluginServerOutput {
        sessionLock.withLock {
            let output = PluginServerOutput(
                lines: sessionState.serverOutput, isTruncated: sessionState.serverOutputTruncated
            )
            sessionState.serverOutput = []
            sessionState.serverOutputTruncated = false
            return output
        }
    }

    func recordServerOutput(_ lines: [String]) {
        guard !lines.isEmpty else { return }
        sessionLock.withLock {
            let room = max(0, Self.serverOutputLineLimit - sessionState.serverOutput.count)
            sessionState.serverOutput.append(contentsOf: lines.prefix(room))
            if lines.count > room { sessionState.serverOutputTruncated = true }
        }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        try await executeWithReconnect(
            query: query, parameters: [], rowCap: nil, replay: replayPolicy(for: query), followsCode: true
        )
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?
    ) async throws -> PluginQueryResult {
        try await executeWithReconnect(
            query: query,
            parameters: parameters ?? [],
            rowCap: rowCap,
            replay: replayPolicy(for: query),
            followsCode: true
        )
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await executeWithReconnect(
            query: query, parameters: parameters, rowCap: nil, replay: replayPolicy(for: query), followsCode: true
        )
    }

    // Host cleanup takes no action of its own, so a Stop that lands late never holds it back.
    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        try await executeWithReconnect(
            query: query,
            parameters: [],
            rowCap: nil,
            replay: replayPolicy(for: query),
            followsCode: !context.isHostCleanup,
            hostSplit: context.hostSplit,
            byteLimit: context.resultByteLimit
        )
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await executeWithReconnect(
            query: query,
            parameters: parameters ?? [],
            rowCap: rowCap,
            replay: replayPolicy(for: query),
            followsCode: true,
            hostSplit: context.hostSplit,
            byteLimit: context.resultByteLimit
        )
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await executeWithReconnect(
            query: query,
            parameters: parameters,
            rowCap: nil,
            replay: replayPolicy(for: query),
            followsCode: true,
            hostSplit: context.hostSplit,
            byteLimit: context.resultByteLimit
        )
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        rowStream(query: query, hostSplit: false)
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        rowStream(query: query, hostSplit: context.hostSplit)
    }

    // Every statement has to be safe, or `SELECT ...; DELETE ...` would replay the DELETE on a rebuilt connection.
    // Nil while the session's BACKSLASH_ESCAPE is unknown.
    var backslashEscapes: Bool? {
        switch textEscaping {
        case .backslashEscape: true
        case .backslashLiteral: false
        case .unknown: nil
        }
    }

    func replayPolicy(for query: String) -> DamengReplayPolicy {
        let escapes = backslashEscapes
        let statements = DamengScriptSplitter.statements(in: query, backslashEscapes: escapes == true)
        guard !statements.isEmpty else { return .reportFailure }
        let typeNames = DamengPlugin.sqlDialect?.dataTypes ?? []
        let safe = statements.allSatisfy {
            DamengStatementClassifier.isSafeToReplay($0, backslashEscapes: escapes, typeNames: typeNames)
        }
        return safe ? .replayable : .reportFailure
    }

    // DM8 has no nested transactions: a BEGIN inside one changes nothing. One begun on a session that was lost since
    // replaces it, since nothing of it is left on the server.
    func beginTransaction() async throws {
        let session = try await connection.beginTransaction()
        sessionLock.withLock { sessionState.transactionSession = session }
    }

    // A cancellation that left the connection open was never sent or was undone, so the transaction is still open. A
    // COMMIT or ROLLBACK the server refused closes the session, which rolls it back, and one cut by a closed connection
    // may have landed.
    func commitTransaction() async throws {
        if transactionHold == .lost {
            forgetTransaction()
            throw transactionLost()
        }
        try await endingTransaction(isCommit: true) { try await self.connection.commitTransaction() }
    }

    // The server rolled a lost transaction back with its session, so there is nothing left to send.
    func rollbackTransaction() async throws {
        if transactionHold == .lost {
            forgetTransaction()
            return
        }
        // Apart from the caller's task: an owner cancelled mid-write still rolls back, or a session a DBA Stop kept
        // would hold its writes and locks.
        try await endingTransaction(isCommit: false) {
            try await Task { try await self.connection.rollbackTransaction() }.value
        }
    }

    private func endingTransaction(isCommit: Bool, _ end: @Sendable () async throws -> Void) async throws {
        let wasOpen = connection.isOpen
        do {
            try await end()
        } catch is CancellationError {
            guard !connection.isOpen else { throw CancellationError() }
            forgetTransaction()
            guard isCommit else { throw CancellationError() }
            throw Self.commitOutcomeUnknown
        } catch let error as DamengError where error.closedConnection {
            forgetTransaction()
            if error.serverCode != 0 {
                throw DamengError(
                    message: String(
                        format: String(localized: "%@ The connection was closed, so the transaction was rolled back."),
                        error.message
                    ),
                    closedConnection: true,
                    serverCode: error.serverCode
                )
            }
            throw isCommit && wasOpen ? Self.commitOutcomeUnknown : error
        } catch {
            forgetTransaction()
            throw error
        }
        forgetTransaction()
    }

    private static var commitOutcomeUnknown: DamengError {
        DamengError(
            message: String(localized: """
                The Dameng connection closed while the transaction was committing, so whether it committed is \
                unknown. Check the data before running it again.
                """),
            closedConnection: true
        )
    }

    func switchSchema(to schema: String) async throws {
        let normalized = schema.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalized.isEmpty else {
            throw DamengError(message: String(localized: "The Dameng schema name cannot be empty."))
        }
        let held = transactionHold
        do {
            try await applySchema(normalized)
        } catch let error as DamengError where error.closedConnection && held == .open {
            throw transactionLost()
        } catch let error as DamengError where error.closedConnection && mayRebuildUnnoticed {
            try await reconnect(restoringSchema: normalized)
        }
    }

    func applySchema(_ schema: String) async throws {
        _ = try await executeOnce(query: "SET SCHEMA \(quoteIdentifier(schema))", parameters: [], rowCap: nil)
        let selected = try await readActiveSchema()
        guard selected.caseInsensitiveCompare(schema) == .orderedSame else {
            throw DamengError(message: String(localized: "Dameng did not switch to the requested schema."))
        }
    }

    // A failed read forgets the schema, so the next switch is sent instead of skipped. A closed connection keeps it for
    // the rebuild to restore.
    @discardableResult
    func readActiveSchema(action: UInt64? = nil) async throws -> String {
        do {
            let schema = try await scalarText("SELECT SF_GET_SCHEMA_NAME_BY_ID(CURRENT_SCHID)", action: action)
            activeSchema = schema
            return schema
        } catch {
            if connection.isOpen { activeSchema = nil }
            throw error
        }
    }

    func dropSchema(name: String) async throws {
        guard !DamengSystemSchemas.isProtectedFromDrop(name) else {
            throw DamengError(message: String(localized: "Dameng's built-in schemas cannot be dropped."))
        }
        guard name.caseInsensitiveCompare(activeSchema ?? "") != .orderedSame else {
            throw DamengError(message: String(localized: "Switch away from a schema before dropping it."))
        }
        _ = try await execute(query: "DROP SCHEMA \(quoteIdentifier(name)) CASCADE")
    }

    func quoteIdentifier(_ name: String) -> String {
        SQLQuoting.identifier(name)
    }

    var requiresBackslashEscapingInLiterals: Bool { textEscaping == .backslashEscape }

    // `BACKSLASH_ESCAPE` is a session parameter, so the mode is probed at connect and again after a statement that may
    // change it (`DamengSessionChange`).
    var sessionLexicalState: PluginSessionLexicalState? {
        switch textEscaping {
        case .backslashEscape:
            return PluginSessionLexicalState(
                determined: .backslashEscapesInSingleQuotes,
                enabled: .backslashEscapesInSingleQuotes
            )
        case .backslashLiteral:
            return PluginSessionLexicalState(determined: .backslashEscapesInSingleQuotes, enabled: [])
        case .unknown:
            return nil
        }
    }

    func escapeStringLiteral(_ value: String) -> String {
        let stripped = String(String.UnicodeScalarView(value.unicodeScalars.filter { $0 != "\0" }))
        let escaping: DamengTextEscaping = textEscaping == .backslashLiteral ? .backslashLiteral : .backslashEscape
        return (try? DamengParameterBinder.escapedText(stripped, escaping: escaping)) ?? stripped
    }

    func createViewTemplate() -> String? {
        "CREATE OR REPLACE VIEW view_name AS\nSELECT column1, column2\nFROM table_name\nWHERE condition;"
    }

    func editViewFallbackTemplate(viewName: String) -> String? {
        "CREATE OR REPLACE VIEW \(quoteIdentifier(viewName)) AS\nSELECT * FROM table_name;"
    }

    func castColumnToText(_ column: String) -> String {
        "CAST(\(column) AS VARCHAR(8188))"
    }

    func buildExplainQuery(_ sql: String) -> String? {
        "EXPLAIN \(sql)"
    }

    // DM8 runs one statement per request, so a script goes a statement at a time, each with its own placeholders'
    // values; one statement goes through untouched, terminator and all.
    func executeOnce(
        query: String,
        parameters: [PluginCellValue],
        rowCap: Int?,
        hostSplit: Bool = false,
        byteLimit: Int? = nil,
        action: UInt64? = nil
    ) async throws -> PluginQueryResult {
        let backslashEscapes = textEscaping == .backslashEscape
        let statements = DamengScriptSplitter.statements(
            in: query, backslashEscapes: backslashEscapes, hostSplit: hostSplit
        )
        let binds = try DamengParameterBinder.binds(for: parameters)
        let owned = action == nil
        let action = action ?? connection.beginAction()
        defer { if owned { connection.endAction(action) } }
        var budget = DamengReadBudget(byteLimit: byteLimit)

        guard statements.count > 1 else {
            return try await runOne(query, binds: binds, rowCap: rowCap, budget: budget, action: action)
        }
        let shares = try DamengParameterBinder.distribute(binds, over: statements, backslashEscapes: backslashEscapes)
        var last: PluginQueryResult?
        for (offset, statement) in statements.enumerated() {
            do {
                let result = try await runOne(
                    statement, binds: shares[offset], rowCap: rowCap, budget: budget, action: action
                )
                if byteLimit != nil { budget.spend(Self.byteCount(of: result.rows)) }
                last = result
            } catch let error as DamengError {
                // The statements before it already ran and cannot be rolled back: DM8 commits DDL as it goes.
                throw DamengError(
                    message: String(
                        format: String(localized: "Statement %1$d of %2$d failed: %3$@"),
                        offset + 1, statements.count, error.message
                    ),
                    closedConnection: error.closedConnection,
                    serverCode: error.serverCode,
                    isTimeout: error.isTimeout
                )
            }
        }
        guard let last else {
            throw DamengError(message: String(localized: "This Dameng script contains no statement to run."))
        }
        return last
    }

    // A statement that finished keeps its result though a Stop came in meanwhile: it ran. The connection refuses the
    // action's next statement instead.
    private func runOne(
        _ statement: String,
        binds: [DamengBind],
        rowCap: Int?,
        budget: DamengReadBudget,
        action: UInt64
    ) async throws -> PluginQueryResult {
        let result = try await connection.execute(
            statement, binds: binds, rowCap: rowCap, budget: budget, action: action
        )
        recordServerOutput(result.outputLines)
        try rejectInvalidObject(warningCode: result.warningCode)
        return PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.rowsAffected,
            executionTime: result.executionTime,
            isTruncated: result.isTruncated
        )
    }

    private static func byteCount(of rows: [[PluginCellValue]]) -> Int {
        rows.joined().reduce(0) { total, cell in
            switch cell {
            case .null: total
            case .text(let text): total + text.utf8.count
            case .bytes(let data): total + data.count
            }
        }
    }

    // DM keeps the object, invalid, in place of the one it replaced, so the save has to read as failed.
    func rejectInvalidObject(warningCode: Int32) throws {
        guard warningCode == Self.createdWithCompilationErrors else { return }
        throw DamengError(
            message: String(localized: """
                Dameng created the object with compilation errors, so it is invalid and every call to it fails. \
                Fix the code and run it again.
                """),
            serverCode: warningCode
        )
    }

    // Session probes run on the connection they are given: they are what a reconnect is made of, so routing them
    // back through the retry would recurse.
    private func scalarText(_ query: String, action: UInt64? = nil) async throws -> String {
        let result = try await executeOnce(query: query, parameters: [], rowCap: 1, action: action)
        guard let value = result.rows.first?.first?.asText else {
            throw DamengError(message: String(localized: "Dameng returned an empty metadata result."))
        }
        return value
    }
}
