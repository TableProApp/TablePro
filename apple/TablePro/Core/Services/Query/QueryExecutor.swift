import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

private let queryExecutorLog = Logger(subsystem: "com.TablePro", category: "QueryExecutor")

struct QueryFetchResult {
    let columns: [String]
    let columnTypes: [ColumnType]
    // Mutable so a fold can cut the trailing columns off each row in place.
    var rows: [[PluginCellValue]]
    let executionTime: TimeInterval
    let rowsAffected: Int
    let statusMessage: String?
    let isTruncated: Bool
    let resultColumnMeta: [ResultColumnMeta]?

    /// What the elapsed time was spent on, when the driver could tell.
    var timing: PluginQueryTiming?

    /// What the statement printed on the server, read on its own session.
    var serverOutput: PluginServerOutput = .none

    /// Per row, what the driver finds that row by again.
    var rowLocators: [String?]?
    /// Row index to the columns that row has no field for. See `PluginQueryResult.absentCells`.
    var exportDocuments: [PluginExportDocument]?
    var absentCells: [Int: Set<Int>] = [:]
    var unloadedCells: [Int: [Int: Int]] = [:]
    // See `PluginQueryResult.columnOrigins`.
    var columnOrigins: [PluginColumnOrigin?]?
    // See `PluginQueryResult.valueTypes`.
    var valueTypes: [Int: [String?]] = [:]
    // See `PluginQueryResult.unreadableColumn`.
    var unreadableColumn: String?

    // The column-batch sink (#4523) filled this store directly, so `rows` is empty. nil on the `[[PluginCellValue]]` path.
    var store: StoredResult?

    var resolvedTiming: PluginQueryTiming {
        timing ?? PluginQueryTiming(total: executionTime)
    }

    // The rows the result holds, from whichever path filled it.
    var rowCount: Int { store?.rowCount ?? rows.count }
}

// Columns, view answer and keys only: the row estimate is the count's read, so keys never wait for it.
struct FetchedTableSchema {
    let columns: [ColumnInfo]
    let foreignKeys: [ForeignKeyInfo]?
    var viewRowEditing: PluginViewRowEditing?
}

struct ParsedSchemaMetadata {
    let columnDefaults: [String: String?]
    let columnForeignKeys: [String: ForeignKeyInfo]?
    let columnNullable: [String: Bool]
    let primaryKeyColumns: [String]
    /// Columns the app must never write, whether the server computes the value from an expression
    /// or allocates it from an identity sequence the column cannot override. A `GENERATED ALWAYS
    /// AS IDENTITY` column belongs here for the same reason a stored generated column does: the
    /// engine rejects both an explicit INSERT value and an UPDATE of one.
    let generatedColumns: Set<String>
    let columnIdentity: [String: IdentityKind]
    let columnEnumValues: [String: [String]]
    let columnComments: [String: String]
    /// Whether this came from the table's own schema, rather than from what the result set happened
    /// to carry. Only the schema knows which columns the server owns, so a command that stages a
    /// value from that knowledge waits for it rather than guessing from an empty set.
    let isAuthoritative: Bool
    var rowMatchPolicy: RowMatchPolicy = .none
    var columnDeclaredTypes: [String: String] = [:]
    var viewRowEditing: PluginViewRowEditing?

    // Captured when the cache decision is made: a pinned result selected before the rerun lands repoints the tab.
    static func cached(rows: TableRows, context: TabTableContext) -> ParsedSchemaMetadata {
        var metadata = cached(rows: rows, primaryKeyColumns: context.primaryKeyColumns)
        metadata.viewRowEditing = context.viewRowEditing
        return metadata
    }

    static func cached(rows: TableRows, primaryKeyColumns: [String]) -> ParsedSchemaMetadata {
        ParsedSchemaMetadata(
            columnDefaults: rows.columnDefaults,
            columnForeignKeys: rows.foreignKeysFetched ? rows.columnForeignKeys : nil,
            columnNullable: rows.columnNullable,
            primaryKeyColumns: primaryKeyColumns,
            generatedColumns: rows.generatedColumns,
            columnIdentity: rows.columnIdentity,
            columnEnumValues: rows.columnEnumValues,
            columnComments: rows.columnComments,
            isAuthoritative: rows.hasAuthoritativeSchema,
            rowMatchPolicy: rows.rowMatchPolicy,
            columnDeclaredTypes: rows.columnDeclaredTypes
        )
    }
}

@MainActor
final class QueryExecutor {
    let connection: DatabaseConnection
    var connectionId: UUID { connection.id }

    init(connection: DatabaseConnection) {
        self.connection = connection
    }

    // MARK: - Public orchestrators

    /// The driver is supplied by the caller, which resolved it from the tab's scope.
    /// Looking it up here would tie every query to whichever database the connection
    /// happens to be on.
    /// Runs a statement and, when `failureOutput` is given, reads what it printed on the server; see
    /// ``ServerOutputCapture``. A table tab's own reads pass nil, because nothing they run prints.
    func executeQuery(
        driver: DatabaseDriver,
        sql: String,
        parameters: [Any?]? = nil,
        rowCap: Int?,
        safeModeIsReadOnly: Bool = false,
        allowsColumnSink: Bool = false,
        filling browse: UUID? = nil,
        capturingOutputInto failureOutput: ServerOutputBox?
    ) async throws -> QueryFetchResult {
        guard let failureOutput else {
            return try await executeQuery(
                driver: driver, sql: sql, parameters: parameters, rowCap: rowCap,
                safeModeIsReadOnly: safeModeIsReadOnly, allowsColumnSink: allowsColumnSink, filling: browse
            )
        }
        return try await ServerOutputCapture.running(on: driver, failureOutput: failureOutput) {
            try await executeQuery(
                driver: driver, sql: sql, parameters: parameters, rowCap: rowCap,
                safeModeIsReadOnly: safeModeIsReadOnly, allowsColumnSink: allowsColumnSink, filling: browse
            )
        }
    }

    // `browse` is the grid tab the rows fill, set on that tab's own reads only.
    func executeQuery(
        driver: DatabaseDriver,
        sql: String,
        parameters: [Any?]? = nil,
        rowCap: Int?,
        safeModeIsReadOnly: Bool = false,
        allowsColumnSink: Bool = false,
        filling browse: UUID? = nil
    ) async throws -> QueryFetchResult {
        let context = driver.runContext(safeModeIsReadOnly: safeModeIsReadOnly, filling: browse)
        if let parameters {
            return try await Self.fetchQueryDataParameterized(
                driver: driver,
                sql: sql,
                parameters: parameters,
                rowCap: rowCap,
                context: context,
                allowsColumnSink: allowsColumnSink
            )
        }
        return try await Self.fetchQueryData(
            driver: driver,
            sql: sql,
            rowCap: rowCap,
            context: context,
            allowsColumnSink: allowsColumnSink
        )
    }

    // MARK: - Driver fetch

    // `@concurrent` is what moves these off the main actor: a plain nonisolated async function runs on its caller's
    // actor under NonisolatedNonsendingByDefault (SE-0461), and every caller here is on the main actor.
    /// Bounding a fetch abandons the rest of it, which for some drivers cancels the statement on the
    /// server, so it is only ever offered a cap that `resolveRowCap` produced. That gate excludes
    /// writes and DDL; a caller computing its own cap (the MCP bridge caps a write that RETURNs)
    /// must not route here.
    @concurrent
    nonisolated static func fetchBoundedQueryData(
        driver: DatabaseDriver,
        sql: String,
        rowCap: Int?,
        context: PluginStatementContext? = nil
    ) async throws -> QueryFetchResult? {
        guard let rowCap, rowCap > 0 else { return nil }
        let start = CFAbsoluteTimeGetCurrent()
        let bounded: QueryResult?
        if let context {
            bounded = try await driver.executeBoundedQuery(query: sql, rowCap: rowCap, context: context)
        } else {
            bounded = try await driver.executeBoundedQuery(query: sql, rowCap: rowCap)
        }
        guard let result = bounded else {
            return nil
        }
        let elapsed = CFAbsoluteTimeGetCurrent() - start
        queryExecutorLog.info(
            "[executeBoundedQuery] rows=\(result.rows.count) truncated=\(result.isTruncated) totalTime=\(String(format: "%.3f", elapsed))s"
        )
        return QueryFetchResult(
            columns: result.columns,
            columnTypes: result.columnTypes,
            rows: result.rows,
            executionTime: result.executionTime,
            rowsAffected: result.rowsAffected,
            statusMessage: result.statusMessage,
            isTruncated: result.isTruncated,
            resultColumnMeta: result.columnMeta,
            timing: result.timing,
            rowLocators: result.rowLocators,
            exportDocuments: result.exportDocuments,
            absentCells: result.absentCells,
            columnOrigins: result.columnOrigins,
            valueTypes: result.valueTypes,
            unreadableColumn: result.unreadableColumn
        )
    }

    @concurrent
    nonisolated static func fetchExplainPlan(
        driver: DatabaseDriver,
        statement: String,
        variantId: String
    ) async throws -> QueryFetchResult {
        let result = try await driver.explainPlan(statement: statement, variantId: variantId)
        return QueryFetchResult(
            columns: result.columns,
            columnTypes: result.columnTypes,
            rows: result.rows,
            executionTime: result.executionTime,
            rowsAffected: result.rowsAffected,
            statusMessage: result.statusMessage,
            isTruncated: result.isTruncated,
            resultColumnMeta: result.columnMeta,
            timing: result.timing
        )
    }

    // A non-nil context is what the run carries (Read-Only's, the grid tab it fills), which the bounded read and its
    // fallback both carry.
    @concurrent
    nonisolated static func fetchQueryData(
        driver: DatabaseDriver,
        sql: String,
        rowCap: Int?,
        context: PluginStatementContext? = nil,
        allowsColumnSink: Bool = false
    ) async throws -> QueryFetchResult {
        if allowsColumnSink, driver.providesColumnBatchSink {
            return try await fetchQueryDataViaSink(driver: driver, sql: sql, parameters: nil, rowCap: rowCap, context: context)
        }
        if let bounded = try await fetchBoundedQueryData(driver: driver, sql: sql, rowCap: rowCap, context: context) {
            return bounded
        }
        let start = CFAbsoluteTimeGetCurrent()
        queryExecutorLog.info("[executeUserQuery] sql=\(sql.prefix(100), privacy: .private) rowCap=\(rowCap?.description ?? "nil")")
        let result: QueryResult
        if let context {
            result = try await driver.executeUserQuery(query: sql, rowCap: rowCap, parameters: nil, context: context)
        } else {
            result = try await driver.executeUserQuery(query: sql, rowCap: rowCap, parameters: nil)
        }
        let elapsed = CFAbsoluteTimeGetCurrent() - start
        queryExecutorLog.info("[executeUserQuery] rows=\(result.rows.count) truncated=\(result.isTruncated) driverTime=\(String(format: "%.3f", result.executionTime))s totalTime=\(String(format: "%.3f", elapsed))s")
        return QueryFetchResult(
            columns: result.columns,
            columnTypes: result.columnTypes,
            rows: result.rows,
            executionTime: result.executionTime,
            rowsAffected: result.rowsAffected,
            statusMessage: result.statusMessage,
            isTruncated: result.isTruncated,
            resultColumnMeta: result.columnMeta,
            timing: result.timing,
            rowLocators: result.rowLocators,
            exportDocuments: result.exportDocuments,
            absentCells: result.absentCells,
            columnOrigins: result.columnOrigins,
            valueTypes: result.valueTypes,
            unreadableColumn: result.unreadableColumn
        )
    }

    // `[Any?]` is not Sendable, so this one stays on its caller's actor; the driver call it makes leaves it at
    // `PluginDriverAdapter`, which converts the parameters first.
    nonisolated static func fetchQueryDataParameterized(
        driver: DatabaseDriver,
        sql: String,
        parameters: [Any?],
        rowCap: Int?,
        context: PluginStatementContext? = nil,
        allowsColumnSink: Bool = false
    ) async throws -> QueryFetchResult {
        if allowsColumnSink, driver.providesColumnBatchSink {
            return try await fetchQueryDataViaSink(driver: driver, sql: sql, parameters: parameters, rowCap: rowCap, context: context)
        }
        let start = CFAbsoluteTimeGetCurrent()
        queryExecutorLog.info("[executeUserQueryParameterized] sql=\(sql.prefix(100), privacy: .private) rowCap=\(rowCap?.description ?? "nil") params=\(parameters.count)")
        let result: QueryResult
        if let context {
            result = try await driver.executeUserQuery(query: sql, rowCap: rowCap, parameters: parameters, context: context)
        } else {
            result = try await driver.executeUserQuery(query: sql, rowCap: rowCap, parameters: parameters)
        }
        let elapsed = CFAbsoluteTimeGetCurrent() - start
        queryExecutorLog.info("[executeUserQueryParameterized] rows=\(result.rows.count) truncated=\(result.isTruncated) driverTime=\(String(format: "%.3f", result.executionTime))s totalTime=\(String(format: "%.3f", elapsed))s")
        return QueryFetchResult(
            columns: result.columns,
            columnTypes: result.columnTypes,
            rows: result.rows,
            executionTime: result.executionTime,
            rowsAffected: result.rowsAffected,
            statusMessage: result.statusMessage,
            isTruncated: result.isTruncated,
            resultColumnMeta: result.columnMeta,
            timing: result.timing,
            rowLocators: result.rowLocators,
            exportDocuments: result.exportDocuments,
            absentCells: result.absentCells,
            columnOrigins: result.columnOrigins,
            valueTypes: result.valueTypes,
            unreadableColumn: result.unreadableColumn
        )
    }

    // The column-batch sink path (#4523): the driver writes cells straight into the store, so no `[[PluginCellValue]]`
    // is built. The store is left open for `markComplete` to seal, as the row-append path leaves it. Values shown are
    // byte-identical: the store holds the same cells the row-append path would, read the same by window, sort and filter.
    // Stays on the caller's isolation (no `@concurrent`) so the parameterized path can pass its non-Sendable `[Any?]`;
    // the driver call hops at `PluginDriverAdapter`, which converts the parameters first.
    nonisolated static func fetchQueryDataViaSink(
        driver: DatabaseDriver,
        sql: String,
        parameters: [Any?]?,
        rowCap: Int?,
        context: PluginStatementContext?
    ) async throws -> QueryFetchResult {
        let start = CFAbsoluteTimeGetCurrent()
        let sink = StoredResultSink(rowCap: rowCap)
        let result = try await driver.executeUserQuery(
            query: sql, rowCap: rowCap, parameters: parameters, context: context ?? PluginStatementContext(), into: sink
        )
        let elapsed = CFAbsoluteTimeGetCurrent() - start
        let stored = sink.stored
            ?? StoredResult.make(columns: result.columns, columnTypeNames: [], rows: [[PluginCellValue]](), cut: result.isTruncated)
        queryExecutorLog.info("[executeUserQuerySink] rows=\(stored.rowCount) truncated=\(result.isTruncated) driverTime=\(String(format: "%.3f", result.executionTime))s totalTime=\(String(format: "%.3f", elapsed))s")
        return QueryFetchResult(
            columns: result.columns,
            columnTypes: result.columnTypes,
            rows: [],
            executionTime: result.executionTime,
            rowsAffected: result.rowsAffected,
            statusMessage: result.statusMessage,
            isTruncated: result.isTruncated,
            resultColumnMeta: result.columnMeta,
            timing: result.timing,
            columnOrigins: result.columnOrigins,
            valueTypes: result.valueTypes,
            store: stored
        )
    }

    // MARK: - Schema fetch + parse

    /// The schema read that runs beside a load's rows, when the load needs one.
    static func schemaFetch(
        tableName: String?,
        isView: Bool,
        isCataloged: Bool = false,
        scope: DatabaseScope,
        knownColumns: [ColumnInfo]? = nil,
        listedForeignKeys: (@MainActor @Sendable () -> [ForeignKeyInfo]?)? = nil
    ) -> Task<FetchedTableSchema, Error>? {
        guard let tableName else { return nil }
        return Task {
            try await fetchTableSchema(
                scope: scope,
                tableName: tableName,
                isView: isView,
                isCataloged: isCataloged,
                knownColumns: knownColumns,
                listedForeignKeys: listedForeignKeys
            )
        }
    }

    // A cancel lands between reads, never on the wire: a late server cancel can reach the next statement on that connection.
    // `isCataloged`: the live catalog lists the name as a table, so a missing key does not make it a view to ask about.
    // `listedForeignKeys` answers from the schema's own read once it landed, asked after the columns so a first open
    // whose bulk read is still running reads the table's keys itself.
    static func fetchTableSchema(
        scope: DatabaseScope,
        tableName: String,
        isView: Bool,
        isCataloged: Bool = false,
        knownColumns: [ColumnInfo]? = nil,
        listedForeignKeys: (@MainActor @Sendable () -> [ForeignKeyInfo]?)? = nil
    ) async throws -> FetchedTableSchema {
        queryExecutorLog.info(
            "[fk] schema fetch start table=\(tableName, privacy: .private(mask: .hash)) db=\(scope.database, privacy: .private(mask: .hash)) schema=\(scope.schema ?? "default", privacy: .private(mask: .hash))"
        )
        let (columns, viewRowEditing) = try await DatabaseManager.shared.withMetadataDriver(
            scope: scope
        ) { driver in
            let columns: [ColumnInfo]
            if let knownColumns {
                columns = knownColumns
            } else {
                columns = try await driver.fetchColumns(table: tableName, schema: scope.schema)
            }
            try Task.checkCancellation()
            // A view has no key of its own; a relation not known as a table asks whenever none shows.
            let asksView = isView || (!isCataloged && !columns.contains { $0.isPrimaryKey })
            let viewRowEditing = asksView
                ? await fetchViewRowEditing(viewName: tableName, isKnownView: isView, scope: scope, on: driver)
                : nil
            return (columns, viewRowEditing)
        }
        try Task.checkCancellation()
        let foreignKeys: [ForeignKeyInfo]?
        if let listed = listedForeignKeys?() {
            foreignKeys = listed
        } else {
            foreignKeys = await fetchForeignKeys(scope: scope, tableName: tableName)
        }
        queryExecutorLog.info(
            "[fk] schema fetch done table=\(tableName, privacy: .private(mask: .hash)) columns=\(columns.count) fks=\(foreignKeys.map { String($0.count) } ?? "failed", privacy: .public)"
        )
        return FetchedTableSchema(columns: columns, foreignKeys: foreignKeys, viewRowEditing: viewRowEditing)
    }

    // A failed check keeps a known view read-only; a relation not known as one stays what it was.
    nonisolated private static func fetchViewRowEditing(
        viewName: String,
        isKnownView: Bool,
        scope: DatabaseScope,
        on driver: DatabaseDriver
    ) async -> PluginViewRowEditing? {
        do {
            return try await driver.fetchViewRowEditing(view: viewName, schema: scope.schema)
        } catch {
            queryExecutorLog.error(
                "View row editing check failed for \(viewName, privacy: .private(mask: .hash)): \(error.publicLogShape, privacy: .public)"
            )
            return isKnownView ? .readOnly(.couldNotCheck) : nil
        }
    }

    private static func fetchForeignKeys(scope: DatabaseScope, tableName: String) async -> [ForeignKeyInfo]? {
        do {
            return try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
                try await driver.fetchForeignKeys(table: tableName, schema: scope.schema)
            }
        } catch {
            queryExecutorLog.error(
                "[fk] FK fetch failed for \(tableName, privacy: .private(mask: .hash)): \(error.publicLogShape, privacy: .public)"
            )
            return nil
        }
    }

    static func parseSchemaMetadata(
        _ schema: FetchedTableSchema,
        rowMatchExcludedTypePrefixes: [String] = [],
        rowMatchTextTypePrefixes: [String] = [],
        readsWholeFloats: Bool = false
    ) -> ParsedSchemaMetadata {
        var defaults: [String: String?] = [:]
        var nullable: [String: Bool] = [:]
        var identity: [String: IdentityKind] = [:]
        var declaredTypes: [String: String] = [:]
        for col in schema.columns {
            defaults[col.name] = col.defaultValue
            nullable[col.name] = col.isNullable
            identity[col.name] = col.identityKind
            declaredTypes[col.name] = col.dataType
        }
        let fks = schema.foreignKeys.map(ForeignKeyConstraintSpan.byColumn)
        let viewTarget = schema.viewRowEditing?.writeTarget
        if let viewTarget {
            overlayBaseColumns(of: viewTarget, defaults: &defaults, nullable: &nullable, identity: &identity)
        }
        var enumValues: [String: [String]] = [:]
        var comments: [String: String] = [:]
        for col in schema.columns {
            if let values = col.allowedValues, !values.isEmpty {
                enumValues[col.name] = values
            } else if let values = EnumValueParser.parseMySQLEnumOrSet(from: col.typeNameForClassification), !values.isEmpty {
                enumValues[col.name] = values
            }
            if let comment = col.comment?.nilIfEmpty {
                comments[col.name] = comment
            }
        }
        let floatColumns = readsWholeFloats
            ? Set(schema.columns.filter { MySQLServerValues.isFloatWithoutDecimals($0.dataType) }.map(\.name))
            : []
        return ParsedSchemaMetadata(
            columnDefaults: defaults,
            columnForeignKeys: fks,
            columnNullable: nullable,
            primaryKeyColumns: viewTarget?.keyColumns ?? schema.columns.filter { $0.isPrimaryKey }.map(\.name),
            generatedColumns: Set(
                schema.columns
                    .filter { $0.isGenerated || $0.identityKind == .always }
                    .map(\.name)
            ).union(viewTarget?.readOnlyColumns ?? []),
            columnIdentity: identity,
            columnEnumValues: enumValues,
            columnComments: comments,
            isAuthoritative: true,
            rowMatchPolicy: RowMatchPolicy(
                excludedColumns: columns(in: schema.columns, typedAnyOf: rowMatchExcludedTypePrefixes),
                textColumns: columns(in: schema.columns, typedAnyOf: rowMatchTextTypePrefixes).subtracting(floatColumns),
                floatColumns: floatColumns
            ),
            columnDeclaredTypes: declaredTypes,
            viewRowEditing: schema.viewRowEditing
        )
    }

    // A view's own catalog entry knows nothing of the defaults, identity and nullability of the table it writes.
    private static func overlayBaseColumns(
        of target: PluginViewWriteTarget,
        defaults: inout [String: String?],
        nullable: inout [String: Bool],
        identity: inout [String: IdentityKind]
    ) {
        for (viewColumn, base) in target.baseColumns {
            if (defaults[viewColumn] ?? nil) == nil, let value = base.defaultValue { defaults[viewColumn] = value }
            nullable[viewColumn] = base.isNullable
            if base.assignsValue { identity[viewColumn] = base.acceptsWrites ? .byDefault : .always }
        }
    }

    /// Both halves of a `RowMatchPolicy` are the columns whose declared type starts with one of the
    /// given prefixes, so they share one resolver.
    static func columns(in columns: [ColumnInfo], typedAnyOf typePrefixes: [String]) -> Set<String> {
        guard !typePrefixes.isEmpty else { return [] }
        return Set(columns.filter { column in
            let dataType = column.typeNameForClassification.uppercased()
            return typePrefixes.contains { dataType.hasPrefix($0) }
        }.map(\.name))
    }

    static func inlineMetadata(from meta: [ResultColumnMeta]?, columns: [String]) -> ParsedSchemaMetadata? {
        guard let meta, !meta.isEmpty, meta.count == columns.count else { return nil }
        var nullable: [String: Bool] = [:]
        var primaryKeys: [String] = []
        var identity: [String: IdentityKind] = [:]
        for (index, column) in columns.enumerated() {
            nullable[column] = meta[index].isNullable
            if meta[index].isPrimaryKey {
                primaryKeys.append(column)
            }
            /// The result set reports only that the server allocates the column, never whether it
            /// would refuse an explicit value, so the writable kind is the safe reading.
            if meta[index].isAutoIncrement {
                identity[column] = .byDefault
            }
        }
        return ParsedSchemaMetadata(
            columnDefaults: [:],
            columnForeignKeys: nil,
            columnNullable: nullable,
            primaryKeyColumns: primaryKeys,
            generatedColumns: [],
            columnIdentity: identity,
            columnEnumValues: [:],
            columnComments: [:],
            isAuthoritative: false
        )
    }

    // MARK: - Row cap policy

    static func resolveRowCap(
        sql: String,
        tabType: TabType,
        databaseType: DatabaseType,
        readings: SQLLexicalReadings? = nil
    ) -> Int? {
        let dataGridSettings = AppSettingsManager.shared.dataGrid
        guard dataGridSettings.truncateQueryResults,
              qualifiesForRowCap(sql: sql, tabType: tabType, databaseType: databaseType, readings: readings)
        else {
            return nil
        }
        let cap = dataGridSettings.validatedQueryResultRowCap
        return cap > 0 ? cap : nil
    }

    private static let rowProducingKeywords: Set<String> = ["SELECT", "WITH", "TABLE", "VALUES"]

    static func qualifiesForRowCap(
        sql: String,
        tabType: TabType,
        databaseType: DatabaseType,
        readings: SQLLexicalReadings? = nil
    ) -> Bool {
        guard tabType == .query else { return false }
        let keyword = QueryClassifier.leadingKeyword(of: sql, grammar: readings?.execution ?? databaseType.lexicalGrammar)
        return rowProducingKeywords.contains(keyword)
            && !QueryClassifier.isWriteQuery(sql, databaseType: databaseType, readings: readings)
            && !isDDLStatement(sql)
    }

    private static let ddlPrefixes: [String] = [
        "CREATE", "DROP", "ALTER", "TRUNCATE", "RENAME",
    ]

    static func isDDLStatement(_ sql: String) -> Bool {
        let trimmed = sql.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        return ddlPrefixes.contains { trimmed.hasPrefix($0) }
    }

    // MARK: - Parameter detection

    static func detectAndReconcileParameters(
        sql: String,
        existing: [QueryParameter],
        grammar: SQLLexicalGrammar = SQLParameterExtractor.unspecifiedGrammar
    ) -> [QueryParameter] {
        let detectedNames = SQLParameterExtractor.extractParameters(from: sql, grammar: grammar)
        guard !detectedNames.isEmpty else { return [] }

        let existingByName = Dictionary(
            existing.map { ($0.name, $0) },
            uniquingKeysWith: { first, _ in first }
        )

        return detectedNames.map { name in
            if let existing = existingByName[name] {
                return existing
            }
            return QueryParameter(name: name)
        }
    }
}
