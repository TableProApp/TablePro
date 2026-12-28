import Foundation

// ASCII digits by scalar: an engine reads `١٢`, `１`, `½` or a digit a combining mark follows as a name, not a number,
// so such text written bare would be a column reference.
public enum PluginNumericLiteral {
    public static func isValid(_ value: String) -> Bool {
        var scalars = value.unicodeScalars.makeIterator()
        var hasDigit = false
        var hasDot = false
        var hasExponent = false
        var first = true
        while let scalar = scalars.next() {
            defer { first = false }
            if first, scalar == "-" || scalar == "+" { continue }
            if isDigit(scalar) {
                hasDigit = true
                continue
            }
            if scalar == ".", !hasDot, !hasExponent {
                hasDot = true
                continue
            }
            if scalar == "e" || scalar == "E", hasDigit, !hasExponent {
                hasExponent = true
                hasDigit = false
                guard let next = scalars.next() else { return false }
                if isDigit(next) {
                    hasDigit = true
                } else if next != "+", next != "-" {
                    return false
                }
                continue
            }
            return false
        }
        return hasDigit
    }

    private static func isDigit(_ scalar: Unicode.Scalar) -> Bool {
        ("0"..."9").contains(scalar)
    }
}

@frozen
public enum ParameterStyle: String, Sendable {
    case questionMark  // ?
    case dollar        // $1, $2
}

public struct PluginRowChange: Sendable {
    @frozen
    public enum ChangeType: Sendable {
        case insert
        case update
        case delete
    }

    // One row can arrive as several changes, each with its own key and the row as it stands before that change.
    public let rowIndex: Int
    public let type: ChangeType
    public let cellChanges: [(columnIndex: Int, columnName: String, oldValue: PluginCellValue, newValue: PluginCellValue)]
    // An insert made by duplicating or pasting carries the row it was filled from, as the grid had read it. A value
    // edited since is only in `insertedRowData`, which is what a driver writes.
    public let originalRow: [PluginCellValue]?

    /// The columns the row has no field for once the change is applied: a field an update removes,
    /// or a field a new row leaves out. Only an engine that declares `supportsFieldRemoval` is
    /// shown rows with such cells, so every other driver can ignore it.
    public var absentColumns: Set<Int>?

    /// The columns whose new value is a SQL expression the host vetted, such as `now()`, to be written as it is
    /// rather than bound as text: an update's `cellChanges`, or a new row's `insertedRowData` cells. Only a driver
    /// that declares `PluginCapabilities.cellExpressions` is handed any.
    public var expressionColumns: Set<Int>?

    // The columns whose new value is the column's default rather than a value: an update's `cellChanges`, or a new
    // row's `insertedRowData` cells. Such a cell still holds the text `__DEFAULT__`, which a driver built before this
    // field reads as the default. Every other cell is a value, that text included.
    public var defaultColumns: Set<Int>?

    // The new values that have a type of their own to keep, by column index: a copied row's cells, or an edit's that puts
    // an old value back. See `PluginQueryResult.valueTypes`.
    public var valueTypes: [Int: String]?

    public init(
        rowIndex: Int,
        type: ChangeType,
        cellChanges: [(columnIndex: Int, columnName: String, oldValue: PluginCellValue, newValue: PluginCellValue)],
        originalRow: [PluginCellValue]?
    ) {
        self.rowIndex = rowIndex
        self.type = type
        self.cellChanges = cellChanges
        self.originalRow = originalRow
    }

    public func isColumnDefault(_ columnIndex: Int) -> Bool {
        defaultColumns?.contains(columnIndex) ?? false
    }
}

public protocol PluginDatabaseDriver: AnyObject, Sendable {
    var capabilities: PluginCapabilities { get }

    func connect() async throws
    func connect(reportingStage report: @escaping ConnectionStageReporter) async throws
    func disconnect()
    func ping() async throws

    func execute(query: String) async throws -> PluginQueryResult

    /// The same statement with what the host decided about it. This is what the host calls. The default ignores the
    /// context and runs the requirement above, so a driver built before it runs exactly what it ran before.
    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult

    func executeUserQuery(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginQueryResult

    /// The same statement with what the host decided about it. This is what the host calls; the default forwards to
    /// the requirement above.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult

    /// Whether this driver fills a column-batch sink itself (the #4523 sink). The host writes a read straight into the
    /// core store through the sink only when this is true; the default is false, and the driver keeps the frozen
    /// `[[PluginCellValue]]` path unchanged.
    var providesColumnBatchSink: Bool { get }

    /// Runs a user query and writes each row's cells straight into `sink` (the column-batch sink of #4523), returning
    /// the result's shape and run without its rows. The host calls this only when ``providesColumnBatchSink`` is true.
    /// The default replays the frozen `[[PluginCellValue]]` path into the sink, so a driver built before this keeps
    /// loading.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult

    /// Runs a read and stops once `rowCap` rows are known to be exceeded, instead of materializing
    /// the whole result and discarding the tail. Optional: return nil when the driver cannot bound
    /// the fetch at its source.
    ///
    /// Only the host may call this, and only for a statement it has already classified as a read:
    /// bounding a fetch means abandoning the rest of it, which for some drivers means cancelling the
    /// statement on the server.
    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult?

    // The same bounded read with what the host decided about it, under the same contract. The default runs the
    // requirement above for a context that asks nothing that call cannot honor, and returns nil otherwise, so the host
    // falls back to a call that takes the context.
    func executeBoundedQuery(
        query: String,
        rowCap: Int,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult?

    /// Sends `query` to the server as one batch and reads it to the end, returning every result set it produced and
    /// every error it raised. `rowCap` bounds each result set on its own. A driver that implements this declares
    /// ``PluginCapabilities/resultSetBatches``; the default returns nil, and the host runs the text statement by
    /// statement instead.
    ///
    /// Only a failure to run the batch at all throws. A server error inside it is part of the answer, because the
    /// statements after it may still have run and returned results.
    func executeBatch(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginBatchResult?

    // As above. Past `resultByteLimit`, counted over every result set, the batch keeps no more rows and still runs to
    // its end.
    func executeBatch(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginBatchResult?

    // In order, in one exchange, stopping at the first failure: nothing after it reaches the server. One outcome per
    // statement that ran, a failure last. Nil when this batch cannot be held to that, and the host sends each alone.
    func executeStatements(_ statements: [PluginBatchStatement]) async throws -> [PluginBatchStatementOutcome]?

    /// Runs `statement`, a `COPY ... FROM STDIN`, and sends it `rows` a piece at a time through the engine's copy
    /// protocol, holding the session until the copy ends. A driver declares `PluginCapabilities.copyFromStandardInput`
    /// for it; the default throws `PluginDriverUnsupportedOperation.copyFromStandardInput`.
    func copyFromStandardInput(
        statement: String,
        rows: PluginCopyData,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult

    func fetchTables(schema: String?) async throws -> [PluginTableInfo]

    /// What `fetchTables(schema:)` lists for every schema `fetchSchemas()` lists, in one call, each
    /// row carrying its own schema. Nil means the engine has no single call for it, and the host
    /// asks each schema in turn instead.
    func fetchTablesInAllSchemas() async throws -> [PluginTableInfo]?

    /// What `fetchTables(schema:)` lists for each named schema, in one call, each row carrying its own
    /// schema. Nil means the host asks each schema in turn; an empty list answers empty with no query.
    func fetchTables(inSchemas schemas: [String]) async throws -> [PluginTableInfo]?

    /// This session's own temporary tables. A row's `schema` qualifies it in a query, nil where the bare name
    /// reaches it. Asked only of a driver that declares ``PluginCapabilities/temporaryTables``.
    func fetchTemporaryTables() async throws -> [PluginTableInfo]

    func fetchPartitions(table: String, schema: String?) async throws -> [PluginTableInfo]

    /// The same partitions as `fetchPartitions`, with the bound, the ordinal position and the row
    /// estimate that a `PluginTableInfo` has nowhere to put, and with each partition's own schema
    /// rather than its parent's.
    ///
    /// Implement this instead of `fetchPartitions` on a new driver. The default bridges the old
    /// requirement so a plugin built before this existed keeps answering.
    func fetchPartitionDetails(table: String, schema: String?) async throws -> [PluginPartitionInfo]
    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo]
    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo]

    /// The `CREATE INDEX` statements this table needs that `fetchTableDDL` does not already
    /// declare, ready to run, followed by whatever else the engine's own dump tool writes after the
    /// rows (PostgreSQL: a `NOT VALID` check, row-level security, rules). A dump replays them after
    /// the data, so a bulk load is not paying to maintain an index it is about to have rebuilt
    /// anyway, and a check is not run against the rows it was added to skip.
    ///
    /// This is DDL text rather than `PluginIndexInfo` because that struct cannot carry an
    /// expression key, an operator class, an `INCLUDE` list, a storage parameter or a per-column
    /// sort direction. Rendering from it loses a partial GIN index entirely and turns an
    /// `INCLUDE` column into a key column, which is a different index rather than a missing one.
    ///
    /// Returning nothing is the right answer for an engine whose `CREATE TABLE` carries its
    /// indexes inline, and for one that has no secondary indexes at all. A driver that answers
    /// here must not also declare the same indexes in `fetchTableDDL`, or the dump creates each
    /// one twice.
    func fetchIndexDDL(table: String, schema: String?) async throws -> [String]

    /// The `COMMENT` statements that reattach this relation's own comment and its column comments,
    /// ready to run. A dump writes them directly after the object's `CREATE`, which is where every
    /// engine's own tool puts them.
    ///
    /// This is statement text rather than the comment strings, because only the driver knows the
    /// keyword its engine demands: PostgreSQL checks `COMMENT ON TABLE` against the relation's
    /// `relkind` and refuses it on a view with "is not a table".
    ///
    /// Returning nothing is the right answer for an engine whose `CREATE TABLE` carries its comments
    /// inline. A driver that answers here must not also declare the same comments in
    /// `fetchTableDDL`, or the dump sets each one twice.
    func fetchCommentDDL(table: String, schema: String?) async throws -> [String]

    // What one table's DDL shown on its own needs beyond its CREATE, comments and indexes: the sequences and types it
    // reads, created before it, and what a dump adds after every table's rows (foreign keys, a sequence's OWNED BY).
    // Nil keeps the host's own preamble of `fetchDependentSequences` and `fetchDependentTypes`. A dump never reads it.
    func fetchStandaloneTableDDL(table: String, schema: String?) async throws -> PluginStandaloneTableDDL?

    // A driver whose fetchTableMetadata reads rows answers this from the catalog alone.
    func fetchObjectComment(table: String, schema: String?) async throws -> String?
    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo]
    func fetchTriggers(table: String, schema: String?) async throws -> [PluginTriggerInfo]
    func fetchCheckConstraints(table: String, schema: String?) async throws -> [PluginCheckConstraintInfo]
    /// The columns of `table` an UPDATE can never assign, even to the value they hold.
    func fetchImmutableColumns(table: String, schema: String?) async throws -> Set<String>
    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo]
    var providesBulkTriggerFetch: Bool { get }
    func fetchTriggerDDL(_ trigger: PluginTriggerInfo) async throws -> String
    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo]
    func fetchRoutineDDL(_ routine: PluginRoutineInfo) async throws -> String

    /// Scheduled events, which only MySQL and MariaDB have. An engine without them answers empty
    /// and nothing above has to know which engines those are.
    func fetchEvents(schema: String?) async throws -> [PluginEventInfo]
    func fetchEventDDL(_ event: PluginEventInfo) async throws -> String

    // Asked of the live driver, so one plugin can answer per server flavor and version.
    var serverObjectKinds: [PluginServerObjectKind] { get }
    // `schema` is the container for a `.container` kind and nil for a `.database` kind. A server
    // without the catalog answers empty rather than throwing.
    func fetchServerObjects(ofKind kindId: String, schema: String?) async throws -> [PluginServerObjectInfo]
    // Reads one listed object again with its definition; `identity` is the driver's own key.
    func fetchServerObject(_ object: PluginServerObjectInfo) async throws -> PluginServerObjectInfo

    /// The settings the server recorded for an object when it was created and applies whenever it runs, such as a
    /// MySQL routine's `sql_mode`, as statements a script writes around the object's `CREATE`. Nil when there are none.
    func fetchRoutineCreationScope(_ routine: PluginRoutineInfo) async throws -> PluginStatementScope?
    func fetchTriggerCreationScope(_ trigger: PluginTriggerInfo) async throws -> PluginStatementScope?
    func fetchEventCreationScope(_ event: PluginEventInfo) async throws -> PluginStatementScope?

    /// Sequences that stand on their own rather than backing a column. `fetchDependentSequences`
    /// answers the ones a table owns; this answers the rest, which a dump would otherwise drop.
    func fetchSequences(schema: String?) async throws -> [PluginSequenceInfo]
    func fetchUserDefinedTypes(schema: String?) async throws -> [PluginUserDefinedTypeInfo]

    /// What `fetchUserDefinedTypes(schema:)` lists for each named schema, in one call, each type
    /// carrying its own schema. Nil means the host asks each schema in turn.
    func fetchUserDefinedTypes(inSchemas schemas: [String]) async throws -> [PluginUserDefinedTypeInfo]?

    /// The side kinds of a catalog load in as few round trips as the engine allows, one answer per kind asked.
    /// The default asks each kind in turn.
    func fetchCatalogSideObjects(_ request: PluginCatalogSideRequest) async -> PluginCatalogSideObjects

    /// Reads one type again, definition included. The type must be one this driver listed,
    /// because its `identity` is the driver's own key for finding it.
    func fetchUserDefinedType(_ type: PluginUserDefinedTypeInfo) async throws -> PluginUserDefinedTypeInfo
    /// The statement that creates the named relation, whatever kind it is: a view or a materialized
    /// view answers with its own `CREATE VIEW`, never a `CREATE TABLE` rebuilt from its columns, which
    /// most catalogs list for a view as they do for a table. A driver may answer a view here from
    /// `fetchViewDefinition`, or the other way round, but not both.
    func fetchTableDDL(table: String, schema: String?) async throws -> String
    func fetchViewDefinition(view: String, schema: String?) async throws -> String
    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata
    func fetchDatabases() async throws -> [String]
    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata

    var supportsSchemas: Bool { get }
    func fetchSchemas() async throws -> [String]
    func fetchExternalSchemaNames() async throws -> Set<String>
    func switchSchema(to schema: String) async throws
    var currentSchema: String? { get }

    var supportsTransactions: Bool { get }
    func beginTransaction() async throws
    func beginTransaction(mode: PluginTransactionAccessMode) async throws
    func commitTransaction() async throws
    func rollbackTransaction() async throws

    /// What the session is holding, so a caller does not open, commit or roll back a transaction
    /// over one the user already has open. A driver that cannot ask keeps the `.unknown` default.
    func sessionTransactionState() async -> PluginSessionTransactionState

    /// What the session holds beyond what the host reads from the statements it sent. Empty by default.
    var sessionHeldState: PluginSessionHeldState { get }

    /// The host ran the connection's startup commands, which it runs again on every session that replaces this one, so
    /// what they left is no loss. Does nothing by default.
    func startupCommandsFinished()

    /// Reads and consumes what the session printed since the last read, which the app asks for after each statement
    /// the editor runs, on the same session. A driver whose engine prints nothing keeps the empty default.
    func fetchServerOutput() async throws -> PluginServerOutput

    func cancelQuery() throws
    func applyQueryTimeout(_ seconds: Int) async throws

    /// Saves the session settings `purpose` depends on and sets what it needs, all of them or none. Nil when the
    /// engine has nothing to hold, and the work then runs under the session as it is. Its statements are driver setup,
    /// not the user's.
    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope?

    /// Puts back the settings `scope` saved that no longer hold their saved value.
    func closeSessionScope(_ scope: PluginSessionScope) async throws

    /// What the command that hands this connection's held resource back should be called, or nil
    /// when the driver holds nothing it can give up.
    ///
    /// The title belongs to the driver because what is released differs: DuckDB takes a whole-file
    /// write lock that stops every other process opening the same database, so its command is
    /// "Release File Lock", while a server driver gives back a connection slot. A nil title is how
    /// a driver says the command does not apply, and the app leaves it out rather than showing a
    /// command that can never do anything.
    ///
    /// It is a per-connection answer, not a per-engine one: the same DuckDB driver holds a file
    /// lock on a `.duckdb` path and none on a Parquet file or a remote server.
    var releasableResourceCommandTitle: String? { get }

    /// Hands that resource back now, keeping the session alive so the next call re-acquires it.
    ///
    /// A result that did not release is a refusal, not a failure, and carries the reason: a driver
    /// must refuse whenever re-acquiring the resource would not restore what the session is
    /// holding. Committed data has to survive a release; session state generally does not, so
    /// temporary objects, an open transaction, or settings the user changed are all reasons to keep
    /// it and say so. Throwing is reserved for a release that was attempted and failed.
    func releaseIdleResource() async throws -> PluginResourceRelease

    // Builds a new database file from a folder the engine exported, in an engine instance of its own that can reach no
    // file outside `folder`, because the folder's SQL is untrusted. Nothing runs on this connection.
    func importExportedDatabase(from folder: URL, into file: URL) async throws
    var serverVersion: String? { get }
    // What the inspector, the connection test and the assistant show. Read on the main thread, so it returns what
    // `connect()` already read and never asks the server.
    var serverIdentity: PluginServerIdentity? { get }
    /// The warning the server sent with a login that succeeded, in the server's own words, such as an Oracle
    /// password in its grace period, or `nil` when there was none. The app reads it once `connect()` returns.
    var connectionWarning: String? { get }
    var hasLostConnection: Bool { get }
    var parameterStyle: ParameterStyle { get }
    func resolveQueryCompletionProfile(
        databaseTypeId: String,
        base: QueryCompletionProfile
    ) async throws -> QueryCompletionProfile

    var requiresBackslashEscapingInLiterals: Bool { get }

    /// The lexical facts the server decides for this session and the driver has read, such as MySQL's
    /// `NO_BACKSLASH_ESCAPES`. `nil` means the driver cannot tell, which leaves the app reading every value the
    /// engine allows. The app splits statements for execution by it; the Safe Mode and external gates keep reading
    /// every plausible value whatever it says.
    var sessionLexicalState: PluginSessionLexicalState? { get }

    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int?
    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]]
    var providesBulkColumnFetch: Bool { get }
    var fetchesAllColumnsInOneRequest: Bool { get }
    func sampleFieldPaths(table: String, schema: String?, limit: Int) async throws -> [PluginFieldPath]
    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]]
    var providesBulkForeignKeyFetch: Bool { get }
    var tableDDLIncludesForeignKeys: Bool { get }
    func fetchAllIndexes(schema: String?) async throws -> [String: [PluginIndexInfo]]
    var providesBulkIndexFetch: Bool { get }
    // Which `fetchAll...` reads answer every table the way its own read does, so an export may read a schema once
    // instead. A table a declared read leaves out has none of that kind.
    var exportBulkReads: PluginExportBulkReads { get }
    // What an export reads in place of `fetchAllColumns`, `fetchAllForeignKeys` and `fetchAllIndexes`. A String key
    // equates names a server can keep apart (NFC and NFD spellings), so an answer holding two such names throws
    // rather than merge them, and the export reads each table alone.
    func fetchAllColumnsForExport(schema: String?) async throws -> [String: [PluginColumnInfo]]
    func fetchAllForeignKeysForExport(schema: String?) async throws -> [String: [PluginForeignKeyInfo]]
    func fetchAllIndexesForExport(schema: String?) async throws -> [String: [PluginIndexInfo]]
    // `fetchIndexDDL`, `fetchCommentDDL`, `fetchDependentSequences` and `fetchDependentTypes` for every table of the
    // schema, keyed by table name.
    func fetchAllIndexDDL(schema: String?) async throws -> [String: [String]]
    func fetchAllCommentDDL(schema: String?) async throws -> [String: [String]]
    func fetchAllDependentSequences(schema: String?) async throws -> [String: [PluginSequenceInfo]]
    func fetchAllDependentTypes(schema: String?) async throws -> [String: [PluginEnumTypeInfo]]
    // The plain read of the same name, in text that names the object's own schema wherever the session sits.
    func fetchDependentSequencesForExport(table: String, schema: String?) async throws -> [PluginSequenceInfo]
    func fetchDependentTypesForExport(table: String, schema: String?) async throws -> [PluginEnumTypeInfo]
    func fetchViewDefinitionForExport(view: String, schema: String?) async throws -> String
    func fetchRoutineDDLForExport(_ routine: PluginRoutineInfo) async throws -> String
    func fetchTriggerDDLForExport(_ trigger: PluginTriggerInfo) async throws -> String
    // The statements that add the table's foreign keys, each in the state it is in, for after every table's rows. Nil
    // where `fetchForeignKeys` says all there is.
    func fetchForeignKeyDDL(table: String, schema: String?) async throws -> [String]?
    // `fetchTableDDL` for the tables of the schema it can answer from one snapshot, keyed by table name, each the text
    // the per-table read gives. A table it leaves out is read alone.
    func fetchAllTableDDL(schema: String?) async throws -> [String: String]
    // Each table of the schema that table inheritance ties to another, by name. Empty where the engine has none.
    func fetchAllTableInheritance(schema: String?) async throws -> [String: PluginTableInheritance]
    // A read of `qualifiedName` without the rows these descendants hold, which a dump writes into their own tables;
    // nil leaves out every descendant. Names are qualified and quoted. Nil where the engine has no table inheritance.
    func rowSource(of qualifiedName: String, excludingDescendants descendants: [String]?) -> PluginRowSource?
    func fetchAllTableMetadata(schema: String?) async throws -> [String: PluginTableMetadata]
    var providesBulkTableMetadataFetch: Bool { get }
    func fetchAllDatabaseMetadata() async throws -> [PluginDatabaseMetadata]
    func fetchDependentTypes(table: String, schema: String?) async throws -> [(name: String, labels: [String])]
    func fetchDependentSequences(table: String, schema: String?) async throws -> [(name: String, ddl: String)]
    func createDatabaseFormSpec() async throws -> PluginCreateDatabaseFormSpec?
    func createDatabase(_ request: PluginCreateDatabaseRequest) async throws
    /// The form the app shows for a new table in place of its column grid, or nil for the grid.
    func createTableFormSpec(schema: String?) -> PluginCreateTableFormSpec?
    /// The statements that create what the form describes. Throws `PluginCreateTableFormError`
    /// with a message for the user when a value is missing or invalid.
    func createTableStatements(for request: PluginCreateTableRequest, schema: String?) throws -> [String]
    func dropDatabase(name: String) async throws
    func dropSchema(name: String) async throws

    /// Renaming runs rather than generating a statement, because for several engines it is not a
    /// statement: MongoDB renames a collection through an admin command, SQL Server calls
    /// `sp_rename`. The driver also owns the quoting, which differs even between two SQLite
    /// builds here, and the rules for the new name: PostgreSQL and Oracle reject a qualified one,
    /// Snowflake accepts one and treats it as a move.
    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws
    func renameDatabase(name: String, to newName: String) async throws
    func renameSchema(name: String, to newName: String) async throws

    /// The statement the execution gate shows and query history keeps for a document write, or nil
    /// when there is nothing to write. Throws, with a message for the user, when the text cannot be
    /// written as it stands. For an engine whose `DriverPlugin` sets `supportsDocumentEditing`.
    func documentWriteStatement(_ write: PluginDocumentWrite) throws -> String?

    /// Performs the write `documentWriteStatement` described. An edit throws when the stored
    /// document changed after `fetchDocument` read it, and writes nothing.
    func executeDocumentWrite(_ write: PluginDocumentWrite) async throws

    /// The stored document a row's locator names, as the text an edit starts from, or nil when no
    /// document has that locator any more. `locator` is an entry of `PluginQueryResult.rowLocators`
    /// this driver produced. Throws, with a message for the user, when the document cannot be
    /// edited as text.
    func fetchDocument(table: String, schema: String?, locator: String) async throws -> String?

    // A read of the rows these `PluginQueryResult.rowLocators` entries name, each carrying its locator again, or nil when
    // the driver cannot build one. The host then finds those rows by locator rather than by their key's display text.
    func buildLocatorQuery(table: String, schema: String?, locators: [String], columns: [String]) -> String?
    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult

    /// The same statement with what the host decided about it. This is what the host calls; the default forwards to
    /// the requirement above.
    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult

    // Session contexts (optional, switchable session dimensions such as a warehouse or role)
    func fetchSessionContexts() async throws -> [PluginSessionContext]?
    func switchSessionContext(id: String, to value: String) async throws

    // Query building (optional, for NoSQL plugins)
    func buildBrowseQuery(table: String, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int) -> String?
    func buildFilteredQuery(table: String, filters: [(column: String, op: String, value: String)], logicMode: String, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int) -> String?
    func buildBrowseQuery(table: String, schema: String?, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int) -> String?
    // The same page for one tab of the grid: `browse` is that tab's, the same for each page it reads and another for every
    // other tab, so a driver that keeps a window across pages keeps one per tab. The default asks the requirement above.
    func buildBrowseQuery(table: String, schema: String?, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int, browse: UUID) -> String?
    func buildFilteredQuery(table: String, schema: String?, filters: [(column: String, op: String, value: String)], logicMode: String, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int) -> String?
    func buildFilteredQuery(table: String, schema: String?, filters: [(column: String, op: String, value: String)], logicMode: String, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int, columnKinds: [String: PluginColumnKind]) -> String?
    func buildFilteredQuery(table: String, schema: String?, queryFilters: [PluginQueryFilter], logicMode: String, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int, columnKinds: [String: PluginColumnKind]) -> String?
    // Filtered row count (optional, for NoSQL plugins; SQL plugins use COUNT(*) WHERE)
    func fetchFilteredRowCount(table: String, filters: [(column: String, op: String, value: String)], logicMode: String) async throws -> Int?
    func fetchFilteredRowCount(table: String, queryFilters: [PluginQueryFilter], logicMode: String) async throws -> Int?
    // User-initiated exact row count (allowed to be slow; background count caps must not apply)
    func fetchExactRowCount(table: String, schema: String?, filters: [(column: String, op: String, value: String)], logicMode: String) async throws -> Int?
    func fetchExactRowCount(table: String, schema: String?, queryFilters: [PluginQueryFilter], logicMode: String) async throws -> Int?
    // Statement generation (optional, for NoSQL plugins)
    func generateStatements(table: String, columns: [String], primaryKeyColumns: [String], changes: [PluginRowChange], insertedRowData: [Int: [PluginCellValue]], deletedRowIndices: Set<Int>, insertedRowIndices: Set<Int>) -> [(statement: String, parameters: [PluginCellValue])]?
    func generateStatements(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], changes: [PluginRowChange], insertedRowData: [Int: [PluginCellValue]], deletedRowIndices: Set<Int>, insertedRowIndices: Set<Int>) -> [(statement: String, parameters: [PluginCellValue])]?

    /// The statements that write a save's changes, each naming the changes it writes.
    ///
    /// This is what the host calls; `generateStatements` stays for drivers built before it. Return
    /// nil to have the host generate SQL itself. Throw `PluginRowWriteRefusal` for a change, or a
    /// value in one, that this driver cannot write, and never leave it out: the host refuses a save
    /// in which a pending change is named by no statement. An update with no cell changes has
    /// nothing to write and is not a refusal.
    ///
    /// The default runs `generateStatements` on the whole set and returns those statements
    /// unchanged. It then runs it once per change to learn which changes it writes, and the first
    /// statement names all of them, since the default cannot tell which statement writes which.
    /// It holds a driver to every change, not to every value in one: a change that produces any
    /// statement counts as written. A driver that can leave out one value of a change it still
    /// writes implements this requirement and refuses that change instead.
    func generateRowWrites(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], changes: [PluginRowChange], insertedRowData: [Int: [PluginCellValue]], deletedRowIndices: Set<Int>, insertedRowIndices: Set<Int>) throws -> [PluginRowWrite]?

    /// The same question with what the host knows about the table: the columns the server owns and how a keyless row
    /// match has to compare each column. This is what the host calls. The default ignores the context and asks the
    /// requirement above, so a driver built before it writes exactly what it wrote before.
    func generateRowWrites(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], changes: [PluginRowChange], insertedRowData: [Int: [PluginCellValue]], deletedRowIndices: Set<Int>, insertedRowIndices: Set<Int>, context: PluginRowWriteContext) throws -> [PluginRowWrite]?

    /// Writes a row back exactly as it was, key included, to undo a delete.
    ///
    /// `generateStatements` writes an insert for a row the user just added, so it is free to let
    /// the server pick the key and MongoDB's drops `_id` on purpose. Replaying that to undo a
    /// delete produces a different document rather than the one that went missing. Return nil to
    /// say this driver cannot restore a row's identity, and the host will refuse rather than write
    /// something close.
    func generateIdentityPreservingInsert(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], rows: [[PluginCellValue]]) -> [(statement: String, parameters: [PluginCellValue])]?

    /// The same restore for an engine that tells a missing field from NULL. `absentCells` names, by
    /// row index, the columns that row had no field for, which must stay missing rather than come
    /// back as null. The default ignores them and asks the requirement above.
    func generateIdentityPreservingInsert(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], rows: [[PluginCellValue]], absentCells: [Int: Set<Int>]) -> [(statement: String, parameters: [PluginCellValue])]?

    // What the host calls. `context.rowLocators` is keyed by the index in `rows`. The default ignores the context.
    func generateIdentityPreservingInsert(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], rows: [[PluginCellValue]], absentCells: [Int: Set<Int>], context: PluginRowWriteContext) -> [(statement: String, parameters: [PluginCellValue])]?

    // Database switching (SQL Server USE, ClickHouse database switch, etc.)
    func switchDatabase(to database: String) async throws

    /// The database the connection is currently on, when the driver rather than the
    /// connection definition is the authority on that. An embedded engine names its
    /// database from the file it opened, so nothing outside the driver can derive it.
    /// Drivers whose database comes from the connection definition return nil.
    var currentDatabase: String? { get }

    // DDL schema generation (optional, plugins return nil to use default fallback)
    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String?
    func generateModifyColumnSQL(table: String, oldColumn: PluginColumnDefinition, newColumn: PluginColumnDefinition) -> String?
    func generateDropColumnSQL(table: String, columnName: String) -> String?
    func generateAddIndexSQL(table: String, index: PluginIndexDefinition) -> String?
    func generateDropIndexSQL(table: String, indexName: String) -> String?
    func generateModifyIndexSQL(table: String, oldIndexName: String, newIndex: PluginIndexDefinition) -> String?
    func generateAddForeignKeySQL(table: String, fk: PluginForeignKeyDefinition) -> String?
    func generateDropForeignKeySQL(table: String, constraintName: String) -> String?
    func generateAddCheckConstraintSQL(table: String, constraint: PluginCheckConstraintDefinition) -> String?
    func generateDropCheckConstraintSQL(table: String, constraintName: String) -> String?
    func generateRenameCheckConstraintSQL(table: String, from oldName: String, to newName: String) -> String?
    func generateModifyPrimaryKeySQL(table: String, oldColumns: [String], newColumns: [String], constraintName: String?) -> [String]?
    func generateMoveColumnSQL(table: String, column: PluginColumnDefinition, afterColumn: String?) -> String?

    // The schema the caller's scope names, nil for the session's. The defaults forward to the schema-less
    // requirements above, so a driver that only answers those keeps qualifying with its session schema.
    func generateAddColumnSQL(table: String, schema: String?, column: PluginColumnDefinition) -> String?
    func generateModifyColumnSQL(table: String, schema: String?, oldColumn: PluginColumnDefinition, newColumn: PluginColumnDefinition) -> String?
    func generateDropColumnSQL(table: String, schema: String?, columnName: String) -> String?
    func generateAddIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String?
    func generateDropIndexSQL(table: String, schema: String?, indexName: String) -> String?
    // The index as `fetchIndexes` read it, for a driver whose statement depends on what owns it.
    func generateDropIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String?
    func generateModifyIndexSQL(table: String, schema: String?, oldIndexName: String, newIndex: PluginIndexDefinition) -> String?
    func generateAddForeignKeySQL(table: String, schema: String?, fk: PluginForeignKeyDefinition) -> String?
    func generateDropForeignKeySQL(table: String, schema: String?, constraintName: String) -> String?
    func generateAddCheckConstraintSQL(table: String, schema: String?, constraint: PluginCheckConstraintDefinition) -> String?
    func generateDropCheckConstraintSQL(table: String, schema: String?, constraintName: String) -> String?
    func generateRenameCheckConstraintSQL(table: String, schema: String?, from oldName: String, to newName: String) -> String?
    func generateModifyPrimaryKeySQL(table: String, schema: String?, oldColumns: [String], newColumns: [String], constraintName: String?) -> [String]?

    // What the host calls. One entry per request, for a server that refuses a second statement in the same one. The
    // defaults send the single text of the requirements above as one entry.
    func generateAddColumnStatements(table: String, schema: String?, column: PluginColumnDefinition) -> [String]?
    func generateModifyColumnStatements(table: String, schema: String?, oldColumn: PluginColumnDefinition, newColumn: PluginColumnDefinition) -> [String]?

    /// The statements that put `table`'s columns into `desiredOrder`, or nil where the engine
    /// cannot reorder them.
    ///
    /// Supersedes `generateMoveColumnSQL`, which can only say "one `ALTER`, one column" and so
    /// cannot express Oracle's invisible/visible cycle or the create-copy-swap a rebuild engine
    /// needs. The old requirement stays published and defaulted: removing one breaks every plugin
    /// whose witness table hard-references its default.
    ///
    /// `columns` is the table's current definitions in current order, so a driver that has to
    /// restate a column keeps the charset and collation the app already resolved. Anything else a
    /// rebuild needs, the driver queries for itself.
    func generateColumnReorderPlan(
        table: String,
        schema: String?,
        columns: [PluginColumnDefinition],
        desiredOrder: [String]
    ) async throws -> PluginColumnReorderPlan?

    /// The statements that apply `respecification` to `table`, for an engine that can only change
    /// a table by recreating it.
    ///
    /// SQLite is the case this exists for. Its `ALTER TABLE` can rename a table, rename a column,
    /// add a column, drop a column and, since 3.53, add or drop a `CHECK`; it cannot add or drop a
    /// `FOREIGN KEY` at any version. Measured against 3.54, `ADD CONSTRAINT … FOREIGN KEY` is a
    /// syntax error and `DROP CONSTRAINT` on a foreign key answers "constraint may not be dropped".
    ///
    /// Nil where the engine does not need this, which is every engine whose `ALTER TABLE` can say
    /// what the save means: those keep answering the per-change `generate…SQL` requirements, and
    /// nothing asks them for a plan. Nil also for a table the engine cannot reproduce, such as a
    /// virtual table, where a rebuild would destroy what it was meant to change.
    ///
    /// Throws where the respecification is one the engine can describe but must refuse, so the
    /// reason reaches the user instead of a nil that reads as "not supported".
    func generateTableRebuildPlan(
        table: String,
        schema: String?,
        respecification: PluginTableRespecification
    ) async throws -> PluginColumnReorderPlan?

    /// A fingerprint of everything a reorder plan reproduces, cheap enough to take twice.
    ///
    /// A rebuild plan is built before its review sheet opens and run after it closes, and it ends
    /// in a `DROP`. Anything another connection added in between is inside the table the plan is
    /// about to drop and outside the plan that is about to replace it. Comparing this before and
    /// after is what turns that into a refusal instead of silent loss. Nil where the driver cannot
    /// answer, which stands the check down for an engine TablePro never runs a rebuild on anyway.
    func columnReorderSchemaFingerprint(table: String, schema: String?) async throws -> String?

    // A cheap value that changes whenever the catalog does, so a write to a database file that left the schema
    // alone needs no catalog reload. Nil where the engine keeps none; the host then reloads on every change.
    func schemaChangeToken() async throws -> String?

    var unsupportedStructureColumnFields: Set<StructureColumnField> { get }
    var unsupportedIndexTypes: Set<String> { get }
    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String?

    /// Answers for a Structure save as a whole once the driver has read what it depends on: a
    /// refusal, or statements that have to run ahead of the save's own.
    ///
    /// Asked by the Structure tab when it composes a save, for SQL Preview and for Save alike, after
    /// every operation has passed `schemaOperationRefusal(_:)` and on the connection the save is
    /// composed on. A table rebuild and a Compare & Sync script do not ask it. `operations` holds
    /// every change of the save that a `PluginSchemaOperation` can express, in the order their
    /// statements run; foreign key, primary key and check constraint changes other than a rename
    /// have no case and are left out. Throws when the driver cannot read what it has to check,
    /// which stops the save.
    func reviewSchemaChange(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation]
    ) async throws -> PluginSchemaChangeReview

    /// The last question before a Structure save writes anything: why it must not run, or nil.
    ///
    /// Asked on Save alone, never for SQL Preview, after every confirmation and on the connection
    /// that then runs the statements, just before the first of them. `operations` is the list
    /// `reviewSchemaChange(table:schema:operations:)` was given, and `review` is what it answered
    /// then: its leading statements are about to run as the user confirmed them. A driver that
    /// composed them from server state reads that state again and refuses when they would now
    /// differ, because running them would undo whatever changed it. This is where a driver reads
    /// the data itself, which can cost a scan of the table, so it bounds its own reads and stops
    /// them when the task is cancelled. Throws when the driver cannot read what it has to check.
    func schemaChangeRefusalBeforeWriting(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation],
        review: PluginSchemaChangeReview
    ) async throws -> String?

    /// Why a Structure save whose statements all succeeded did not finish, worded for the user, or
    /// nil when it did.
    ///
    /// Asked on Save once the last statement has run, on the same connection. A statement that
    /// changes many rows can succeed and still miss one another client wrote while it ran, so a
    /// driver whose statements can leave such a row reads for it here. `operations` and `review`
    /// are what the save was composed with. The app reports the save as failed with its statements
    /// already run, keeps the edits staged so Save can run them again, and reloads the table's rows.
    /// Throws when the driver cannot read what it checks, which the app reports the same way.
    func schemaChangeShortfallAfterWriting(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation],
        review: PluginSchemaChangeReview
    ) async throws -> String?

    /// Told on the session's own connection that the app changed a table's definition on another
    /// one: a Structure save, a table rebuild or a column reorder, finished or stopped partway. A
    /// driver that keeps what it learned about the table's columns and their types drops it here,
    /// for the table in every database it holds it for, so the next read learns them again. Called
    /// on the main actor while the driver may be running a query, so it only clears what it keeps.
    func tableDefinitionDidChange(table: String, schema: String?)

    /// Why the connected server has no check constraints to list or edit, or nil when it has.
    ///
    /// The engine's capability flags describe its newest release; this describes the server in
    /// front of the user. MySQL before 8.0.16 and MariaDB before 10.2.1 accept
    /// `ADD CONSTRAINT ... CHECK` and discard the clause, so a driver that can tell says so here
    /// and the Constraints tab is not offered. A driver that cannot tell, or one connected to a
    /// server whose version it has not read, returns nil.
    var checkConstraintRefusal: String? { get }

    func generateCreateTableSQL(definition: PluginCreateTableDefinition) -> String?

    /// The statements that create the table, one element per call the driver is sent, each without the `;` that
    /// would separate it from the next.
    ///
    /// ``generateCreateTableSQL(definition:)`` is one string, and a driver that writes the table's indexes after it
    /// puts several statements in it. An engine that runs one statement per call rejects that whole: Oracle 23ai
    /// answers ORA-03405 and creates nothing. Only the driver knows where its own statements end, so a driver whose
    /// DDL holds more than one statement answers here. The default is that one string, sent whole.
    func generateCreateTableStatements(definition: PluginCreateTableDefinition) -> [String]?
    func generateCreateTableStatements(definition: PluginCreateTableDefinition, schema: String?) -> [String]?

    // Definition SQL for clipboard copy (optional — return nil if not supported)
    func generateColumnDefinitionSQL(column: PluginColumnDefinition) -> String?
    func generateIndexDefinitionSQL(index: PluginIndexDefinition, tableName: String?) -> String?
    func generateForeignKeyDefinitionSQL(fk: PluginForeignKeyDefinition) -> String?

    // Table operations (optional — return nil to use app-level fallback)
    func truncateTableStatements(table: String, schema: String?, cascade: Bool) -> [String]?
    func dropObjectStatement(name: String, objectType: String, schema: String?, cascade: Bool) -> String?
    /// Turns the session's foreign key checks off. Runs outside a transaction, on the connection that writes.
    func foreignKeyDisableStatements() -> [String]?
    /// Turns them on whatever they were before; a caller that needs the previous value back holds a session scope.
    func foreignKeyEnableStatements() -> [String]?

    /// `UPDATE <table> SET <assignments> WHERE <predicate>` in this engine's own form, or nil for that form. The host
    /// quotes the table and renders both clauses; a placeholder in them binds in order, assignments first.
    func rowUpdateStatement(table: String, assignments: String, predicate: String) -> String?
    /// `DELETE FROM <table> WHERE <predicate>` in this engine's own form, or nil for that form. A nil predicate
    /// removes every row.
    func rowDeleteStatement(table: String, predicate: String?) -> String?

    /// Creates a schema, for a copy that has just created the database it goes in.
    ///
    /// A new database carries only whatever schema its engine gives it, so duplicating one that
    /// groups its objects into several means creating the rest before any of their tables. Return
    /// nil where the engine has no schemas, or where a schema is not something a statement can
    /// make: on Oracle it is a user, and on SQL Server it needs its own batch. Callers leave those
    /// namespaces out and say so rather than emitting DDL the server will reject.
    func createSchemaStatement(name: String) -> String?

    /// The statements that bring a schema into existence in the state the user asked for: the
    /// `CREATE`, then whatever the engine needs for the owner, the comment and the grants.
    ///
    /// Statement generation rather than execution, so the sheet can show the user exactly what will
    /// run and so one gate authorizes the same text that reaches the server. Return nil where the
    /// engine cannot make a schema from a statement: on Oracle a schema is a user, and on the
    /// engines whose namespace is the database the caller creates a database instead.
    func createSchemaStatements(_ definition: PluginSchemaDefinition) -> [String]?

    /// The statements that rename a schema, for the edit sheet's name field.
    ///
    /// Separate from `renameSchema(name:to:)`, which runs the rename itself and stays for the
    /// inline rename in the sidebar. An engine that can only rename through a call and not a
    /// statement returns nil here and keeps the inline path.
    func renameSchemaStatements(name: String, to newName: String) -> [String]?

    /// The statements that move a schema from `current` to `target`, emitting nothing for a facet
    /// that did not change. The caller passes a `current` it read from the server a moment ago, so
    /// the diff never revokes a grant the user did not see.
    func alterSchemaStatements(from current: PluginSchemaDetails, to target: PluginSchemaDefinition) -> [String]?

    /// The schema's owner, comment and grants. Nil where the engine exposes none of them, which
    /// keeps the edit sheet off the menu rather than showing it with every field empty.
    func fetchSchemaDetails(name: String) async throws -> PluginSchemaDetails?

    /// Sets or clears the comment on a table-like object. `objectType` is the object's type as the
    /// table listing reported it, because engines that key the statement on the kind refuse the
    /// wrong keyword: PostgreSQL answers `COMMENT ON TABLE` on a view with "is not a table". A nil
    /// or empty comment removes it. Return nil for a kind the engine cannot comment on.
    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String?

    /// The table's default character set, collation and AUTO_INCREMENT counter, read live. Nil where the
    /// engine has no such table options.
    func fetchTableOptions(table: String, schema: String?) async throws -> PluginTableOptions?

    /// The character sets, collations and storage engines the server offers any table. Nil where the engine
    /// has none.
    func fetchTableOptionsCatalog() async throws -> PluginTableOptionsCatalog?

    /// The character set and collation a new table in `schema` takes when it names none.
    func fetchDefaultTableOptions(schema: String?) async throws -> PluginTableOptions?

    /// The statement that applies `change` to an existing table. Return nil where the engine cannot.
    func tableOptionsStatement(table: String, schema: String?, change: PluginTableOptionsChange) -> String?

    /// The statement that recomputes a materialized view's stored rows. Return nil where the engine
    /// has no materialized views or keeps them current on its own.
    func refreshMaterializedViewStatement(name: String, schema: String?, concurrently: Bool) -> String?

    /// Whether this view can be refreshed without blocking its readers. Return nil where the engine
    /// has no such refresh, so the option is not offered at all.
    func concurrentRefreshAvailability(
        materializedView: String,
        schema: String?
    ) async throws -> PluginConcurrentRefreshAvailability?

    // Nil where the engine does not check, so its views stay read-only.
    func fetchViewRowEditing(view: String, schema: String?) async throws -> PluginViewRowEditing?

    // False where a read of the table can return two rows with one primary key: a PostgreSQL inheritance parent reads
    // its children's rows, which its own key does not cover. The default is true.
    func primaryKeyNamesOneRow(table: String, schema: String?) async throws -> Bool

    // Nil where the engine has no sequences, which keeps the sequence commands off the menu.
    func fetchSequenceDetails(sequence: String, schema: String?) async throws -> PluginSequenceDetails?

    func sequenceNextValueStatement(
        for sequence: PluginSequenceDetails,
        nextValue: PluginSequenceNextValue
    ) -> String?

    // Names only the settings that differ from `sequence`; nil when none do.
    func alterSequenceStatement(
        for sequence: PluginSequenceDetails,
        settings: PluginSequenceSettings
    ) -> String?

    // Maintenance operations (optional — return nil if not supported)
    func supportedMaintenanceOperations() -> [String]?
    func maintenanceStatements(operation: String, table: String?, schema: String?, options: [String: String]) -> [String]?

    /// The maintenance operations this driver offers, each carrying the object kinds it may name, the
    /// scope its statement has and the options it reads. Return nil where the engine has no
    /// maintenance at all.
    ///
    /// `supportedMaintenanceOperations()` answers bare names, which cannot say any of that, so the
    /// app offered every operation on every object and hand-wrote its own preview of the SQL. A
    /// driver that answers this one is the single source of both.
    func maintenanceOperations() -> [PluginMaintenanceOperation]?

    // EXPLAIN query building (optional)
    func buildExplainQuery(_ sql: String) -> String?

    // For a variant declared with ExplainStep.driver. The statement carries no prefix.
    func explainPlan(statement: String, variantId: String) async throws -> PluginQueryResult

    func injectRowLimit(_ sql: String, limit: Int) -> String?

    // Rows `offset + 1` to `offset + limit` of `statement` in the connected server's spelling, `columns` in order where it must name them; nil keeps the dialect's.
    func windowedStatement(_ statement: String, columns: [String], limit: Int, offset: Int) -> String?

    func quoteIdentifier(_ name: String) -> String

    func escapeStringLiteral(_ value: String) -> String

    func createViewTemplate() -> String?
    func editViewFallbackTemplate(viewName: String) -> String?
    func createSequenceTemplate() -> String?
    func castColumnToText(_ column: String) -> String

    // Trigger editing (optional — return nil when unsupported)
    func createTriggerTemplate(table: String, schema: String?) -> String?
    func fetchTriggerDefinition(name: String, table: String, schema: String?) async throws -> String?
    func generateDropTriggerSQL(name: String, table: String, schema: String?) -> String?
    func generateDropRoutineSQL(name: String, signature: String?, schema: String?, isFunction: Bool) -> String?
    // A dump's drop of a table, view or materialized view, which succeeds when the relation is missing. Nil keeps the
    // export's own `DROP ... IF EXISTS`.
    func generateDropRelationSQL(name: String, kind: PluginExportObjectKind, schema: String?) -> String?
    var triggerEditUsesReplace: Bool { get }

    /// Whether an object whose definition this driver reports as `CREATE OR REPLACE` is replaced by running that
    /// definition alone: swapped in one statement, with a statement the engine refuses leaving the old object as it
    /// was.
    ///
    /// Dropping first is what loses the object when the new definition fails, and on an engine that commits DDL
    /// implicitly nothing brings it back. Measured on Oracle 23ai, a replacement refused with ORA-04079 or ORA-00942
    /// left the existing trigger VALID. PostgreSQL does not qualify: it refuses a `CREATE OR REPLACE FUNCTION` whose
    /// return type changed, which a `DROP` first allows. Defaults to false, which keeps the `DROP`.
    var replacesDefinitionsInPlace: Bool { get }

    /// Whether a function and a procedure of one name are one object to this engine. PostgreSQL, SQL Server and
    /// Oracle keep one namespace for both; MySQL keeps two, so function `calc` and procedure `calc` stand side by
    /// side. Defaults to true.
    var routinesShareOneNamespace: Bool { get }

    var supportsTransactionalDDL: Bool { get }

    // User-defined type editing (optional: return nil when unsupported)
    func createTypeTemplate(schema: String?) -> String?
    func generateAddEnumLabelSQL(
        type: PluginUserDefinedTypeInfo,
        label: String,
        placement: PluginEnumLabelPlacement?
    ) -> String?
    func generateRenameEnumLabelSQL(type: PluginUserDefinedTypeInfo, from oldLabel: String, to newLabel: String) -> String?
    func generateDropTypeSQL(type: PluginUserDefinedTypeInfo) -> String?

    /// The statements that create a type. Nil for a kind the engine cannot create from a statement,
    /// which keeps that kind off the New Type sheet.
    func createUserDefinedTypeStatements(_ definition: PluginUserDefinedTypeDefinition) -> [String]?

    /// The statements for one queued change. Nil for a change this engine or server version cannot
    /// make, which keeps it out of the editor.
    func alterUserDefinedTypeStatements(type: PluginUserDefinedTypeInfo, change: PluginUserDefinedTypeChange) -> [String]?

    /// Whether this server refuses the change's statements inside a transaction block, so a save
    /// holding it has to run each statement on its own.
    func userDefinedTypeChangeRunsOutsideTransaction(_ change: PluginUserDefinedTypeChange) -> Bool

    /// `cascade` also drops what depends on the type. Nil when the engine has no such drop.
    func generateDropTypeSQL(type: PluginUserDefinedTypeInfo, cascade: Bool) -> String?

    // All-tables metadata SQL (optional — returns nil for non-SQL databases)
    func allTablesMetadataSQL(schema: String?) -> String?

    // Default export query (optional — returns nil to use app-level fallback)
    func defaultExportQuery(table: String) -> String?
    func defaultExportQuery(table: String, schema: String?) -> String?

    // Streaming row fetch for export
    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error>

    /// The same stream with what the host decided about the statement. This is what the host calls; the default
    /// forwards to the requirement above.
    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error>
    func streamExportRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginExportStreamElement, Error>

    // A SQL literal that stores `value` as the type `PluginQueryResult.valueTypes` gave for it, or as its column's type.
    // Nil when that type does not hold the value whole or needs no literal of its own, and the host then writes the
    // value as any other.
    func literal(for value: PluginCellValue, valueType: String) -> String?

    // A select item that reads, for each row, the type a value of `column` holds, as `PluginQueryResult.valueTypes`
    // spells it. Nil for a column whose own type says it.
    func valueTypeExpression(forColumn column: String, typeName: String) -> String?
}

public extension PluginDatabaseDriver {
    var capabilities: PluginCapabilities { [] }

    func literal(for value: PluginCellValue, valueType: String) -> String? { nil }

    func valueTypeExpression(forColumn column: String, typeName: String) -> String? { nil }

    /// A driver that cannot see inside its own connect keeps the plain path. The app still
    /// reports the stages either side of this call, so the window is never blank.
    func connect(reportingStage report: @escaping ConnectionStageReporter) async throws {
        try await connect()
    }

    func fetchTriggers(table: String, schema: String?) async throws -> [PluginTriggerInfo] { [] }

    func fetchCheckConstraints(table: String, schema: String?) async throws -> [PluginCheckConstraintInfo] { [] }
    func fetchImmutableColumns(table: String, schema: String?) async throws -> Set<String> { [] }

    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] { [] }

    /// Answers whether `fetchAllTriggers` lists a whole schema's triggers. The default above
    /// returns nothing rather than looping, so a caller that wants triggers has to know whether
    /// this driver answers at all before it decides to ask per table. False is the safe answer: it
    /// costs a round trip per table and reports every trigger, where a wrong true reports none.
    var providesBulkTriggerFetch: Bool { false }

    func fetchTriggerDDL(_ trigger: PluginTriggerInfo) async throws -> String {
        if let definition = trigger.definition, !definition.isEmpty { return definition }
        guard let table = trigger.table else {
            throw PluginObjectSourceError.unsupported(trigger.name)
        }
        guard let existing = try await fetchTriggerDefinition(
            name: trigger.name,
            table: table,
            schema: trigger.schema
        ) else {
            throw PluginObjectSourceError.unsupported(trigger.name)
        }
        return existing
    }

    /// A driver written against `PluginProcedureFunctionSupport` keeps working untouched: the
    /// runtime fills this requirement from here, and here adopts that conformance. The app only
    /// ever calls this one, so nothing above PluginKit has to know the older protocol exists.
    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo] {
        guard let legacy = self as? PluginProcedureFunctionSupport else { return [] }
        let procedures = try await legacy.fetchProcedures(schema: schema)
        let functions = try await legacy.fetchFunctions(schema: schema)
        return procedures.map { $0.adopting(kind: .procedure, schema: schema) }
            + functions.map { $0.adopting(kind: .function, schema: schema) }
    }

    func fetchEvents(schema: String?) async throws -> [PluginEventInfo] { [] }

    func fetchEventDDL(_ event: PluginEventInfo) async throws -> String {
        guard let definition = event.definition, !definition.isEmpty else {
            throw PluginObjectSourceError.unsupported(event.name)
        }
        return definition
    }

    var serverObjectKinds: [PluginServerObjectKind] { [] }

    func fetchServerObjects(ofKind kindId: String, schema: String?) async throws -> [PluginServerObjectInfo] { [] }

    func fetchServerObject(_ object: PluginServerObjectInfo) async throws -> PluginServerObjectInfo {
        guard let definition = object.definition, !definition.isEmpty else {
            throw PluginObjectSourceError.unsupported(object.name)
        }
        return object
    }

    func fetchRoutineCreationScope(_ routine: PluginRoutineInfo) async throws -> PluginStatementScope? { nil }

    func fetchTriggerCreationScope(_ trigger: PluginTriggerInfo) async throws -> PluginStatementScope? { nil }

    func fetchEventCreationScope(_ event: PluginEventInfo) async throws -> PluginStatementScope? { nil }

    func fetchSequences(schema: String?) async throws -> [PluginSequenceInfo] { [] }

    func fetchRoutineDDL(_ routine: PluginRoutineInfo) async throws -> String {
        guard let legacy = self as? PluginProcedureFunctionSupport else {
            throw PluginObjectSourceError.unsupported(routine.name)
        }
        switch routine.kind {
        case .procedure:
            return try await legacy.fetchProcedureDDL(name: routine.name, schema: routine.schema)
        case .function:
            return try await legacy.fetchFunctionDDL(name: routine.name, schema: routine.schema)
        }
    }

    func fetchUserDefinedTypes(schema: String?) async throws -> [PluginUserDefinedTypeInfo] { [] }

    func fetchUserDefinedTypes(inSchemas schemas: [String]) async throws -> [PluginUserDefinedTypeInfo]? { nil }

    func fetchCatalogSideObjects(_ request: PluginCatalogSideRequest) async -> PluginCatalogSideObjects {
        await fetchCatalogSideObjectsOneByOne(request)
    }

    func fetchUserDefinedType(_ type: PluginUserDefinedTypeInfo) async throws -> PluginUserDefinedTypeInfo {
        guard let definition = type.definition, !definition.isEmpty else {
            throw PluginObjectSourceError.unsupported(type.name)
        }
        return type
    }

    func createTypeTemplate(schema: String?) -> String? { nil }

    func generateAddEnumLabelSQL(
        type: PluginUserDefinedTypeInfo,
        label: String,
        placement: PluginEnumLabelPlacement?
    ) -> String? { nil }

    func generateRenameEnumLabelSQL(
        type: PluginUserDefinedTypeInfo,
        from oldLabel: String,
        to newLabel: String
    ) -> String? { nil }

    func generateDropTypeSQL(type: PluginUserDefinedTypeInfo) -> String? { nil }

    func createUserDefinedTypeStatements(_ definition: PluginUserDefinedTypeDefinition) -> [String]? { nil }

    /// A driver that only answers the two enum label hooks keeps them reachable through this one.
    func alterUserDefinedTypeStatements(
        type: PluginUserDefinedTypeInfo,
        change: PluginUserDefinedTypeChange
    ) -> [String]? {
        switch change {
        case .addEnumLabel(let label, let placement):
            return generateAddEnumLabelSQL(type: type, label: label, placement: placement).map { [$0] }
        case .renameEnumLabel(let oldLabel, let newLabel):
            return generateRenameEnumLabelSQL(type: type, from: oldLabel, to: newLabel).map { [$0] }
        default:
            return nil
        }
    }

    func generateDropTypeSQL(type: PluginUserDefinedTypeInfo, cascade: Bool) -> String? {
        cascade ? nil : generateDropTypeSQL(type: type)
    }

    func userDefinedTypeChangeRunsOutsideTransaction(_ change: PluginUserDefinedTypeChange) -> Bool { false }

    /// Engines whose partitions are metadata on one table object, rather than
    /// separate relations, have nothing to nest and keep the empty default.
    func fetchPartitions(table: String, schema: String?) async throws -> [PluginTableInfo] { [] }

    /// Bridges a driver that only answers `fetchPartitions`. It carries no bound, because that
    /// struct has no room for one.
    ///
    /// Whether the row is a relation is read from the type it declares rather than assumed: the
    /// Kafka driver answers this requirement with broker partitions typed `partition`, and calling
    /// one of those a relation would offer to open and drop a name no server will accept.
    func fetchPartitionDetails(table: String, schema: String?) async throws -> [PluginPartitionInfo] {
        try await fetchPartitions(table: table, schema: schema).map { partition in
            let relationType = PluginPartitionInfo.relationType(forDeclaredType: partition.type)
            return PluginPartitionInfo(
                name: partition.name,
                schema: partition.schema,
                rowCount: partition.rowCount,
                relationType: relationType,
                isSubpartitioned: relationType == "PARTITIONED TABLE"
            )
        }
    }

    func createTriggerTemplate(table: String, schema: String?) -> String? { nil }
    func fetchTriggerDefinition(name: String, table: String, schema: String?) async throws -> String? { nil }
    func generateDropTriggerSQL(name: String, table: String, schema: String?) -> String? { nil }

    /// How this engine drops a routine, given that only some of them accept an argument list.
    ///
    /// PostgreSQL requires one to tell `f(integer)` from `f(text)`, and MySQL rejects one outright,
    /// so a caller cannot spell this itself. Returning nil means the caller's own qualified
    /// `DROP FUNCTION schema.name` is right for this engine.
    func generateDropRoutineSQL(
        name: String,
        signature: String?,
        schema: String?,
        isFunction: Bool
    ) -> String? { nil }
    func generateDropRelationSQL(name: String, kind: PluginExportObjectKind, schema: String?) -> String? { nil }
    var triggerEditUsesReplace: Bool { false }
    var replacesDefinitionsInPlace: Bool { false }
    var routinesShareOneNamespace: Bool { true }
    var supportsTransactionalDDL: Bool { false }

    var supportsSchemas: Bool { false }

    func fetchSchemas() async throws -> [String] { [] }

    func fetchTablesInAllSchemas() async throws -> [PluginTableInfo]? { nil }

    func fetchTables(inSchemas schemas: [String]) async throws -> [PluginTableInfo]? { nil }

    func fetchTemporaryTables() async throws -> [PluginTableInfo] { [] }

    /// Schemas whose objects live in a catalog outside the database itself, such
    /// as Redshift external schemas backed by Glue, Hive, or a federated source.
    /// Engines without that concept keep the empty default.
    func fetchExternalSchemaNames() async throws -> Set<String> { [] }

    func switchSchema(to schema: String) async throws {}

    var currentSchema: String? { nil }

    var supportsTransactions: Bool { true }

    func beginTransaction() async throws {
        _ = try await execute(query: "BEGIN")
    }

    func beginTransaction(mode: PluginTransactionAccessMode) async throws {
        try await beginTransaction()
    }

    func commitTransaction() async throws {
        _ = try await execute(query: "COMMIT")
    }

    func rollbackTransaction() async throws {
        _ = try await execute(query: "ROLLBACK")
    }

    func cancelQuery() throws {}

    func applyQueryTimeout(_ seconds: Int) async throws {}

    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? { nil }

    func closeSessionScope(_ scope: PluginSessionScope) async throws {}

    var releasableResourceCommandTitle: String? { nil }

    func releaseIdleResource() async throws -> PluginResourceRelease { .nothingToRelease }

    func ping() async throws {
        _ = try await execute(query: "SELECT 1")
    }

    var serverVersion: String? { nil }

    var serverIdentity: PluginServerIdentity? { nil }

    var connectionWarning: String? { nil }

    var hasLostConnection: Bool { false }

    var parameterStyle: ParameterStyle { .questionMark }

    func resolveQueryCompletionProfile(
        databaseTypeId: String,
        base: QueryCompletionProfile
    ) async throws -> QueryCompletionProfile {
        base
    }

    var requiresBackslashEscapingInLiterals: Bool { false }

    var sessionLexicalState: PluginSessionLexicalState? { nil }

    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? { nil }

    /// Answers whether `fetchAllColumns` is a single query rather than the N+1 default below, and
    /// whether it reports every column `fetchColumns` reports. Both halves matter: a bulk query
    /// that omits generated columns or their expressions is not a substitute for the per-table
    /// read, and a caller that compares two schemas would report the missing detail as no
    /// difference at all.
    var providesBulkColumnFetch: Bool { false }

    // Whether `fetchAllColumns` reads every table in one request or a fixed few, whatever its completeness.
    var fetchesAllColumnsInOneRequest: Bool { providesBulkColumnFetch }

    // One read per table. A driver with a schema-wide query overrides it.
    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        let tables = try await fetchTables(schema: schema)
        try PluginCatalogNameCollision.requireDistinctSpellings(tables.map(\.name))
        var result: [String: [PluginColumnInfo]] = [:]
        for table in tables {
            try Task.checkCancellation()
            result[table.name] = try await fetchColumns(table: table.name, schema: schema)
        }
        return result
    }

    /// Default: no nested field paths. Document stores override this to sample documents and
    /// report the dotted paths their nested structure exposes, which a flat column list cannot.
    func sampleFieldPaths(table: String, schema: String?, limit: Int) async throws -> [PluginFieldPath] {
        []
    }

    /// Answers whether `fetchTableDDL` already carries the table's FOREIGN KEY constraints, which
    /// every driver returning the server's own CREATE statement does. A SQL export defers foreign
    /// keys to `ALTER TABLE ... ADD CONSTRAINT` after the data, so it must skip that for a driver
    /// answering `true` or the dump declares each constraint twice, and SQLite has no such
    /// statement to declare it with at all.
    ///
    /// Defaults to `false`, which is the behaviour every driver shipped before this existed: the
    /// export adds the foreign keys itself. A driver whose DDL carries them overrides it.
    var tableDDLIncludesForeignKeys: Bool { false }

    /// Answers whether `fetchAllForeignKeys` is a single query rather than the N+1 default below.
    /// The app reads this before fetching a whole schema's foreign keys up front, so a driver that
    /// has not overridden the default is never asked to make one round trip per table. It belongs
    /// on the driver rather than on the database type, because the PostgreSQL plugin registers
    /// CockroachDB and Redshift as variants of its own type and neither has the bulk query.
    var providesBulkForeignKeyFetch: Bool { false }

    // One read per table. A driver with a schema-wide query overrides it.
    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        let tables = try await fetchTables(schema: schema)
        try PluginCatalogNameCollision.requireDistinctSpellings(tables.map(\.name))
        var result: [String: [PluginForeignKeyInfo]] = [:]
        for table in tables {
            try Task.checkCancellation()
            let fks = try await fetchForeignKeys(table: table.name, schema: schema)
            if !fks.isEmpty { result[table.name] = fks }
        }
        return result
    }

    /// Defaults to nothing, which is correct for an engine whose `CREATE TABLE` already carries
    /// its indexes and for one that has none. A driver that overrides this must drop the same
    /// statements from `fetchTableDDL` in the same change.
    func fetchIndexDDL(table: String, schema: String?) async throws -> [String] { [] }

    /// Defaults to nothing, which is correct for an engine whose `CREATE TABLE` already carries its
    /// comments and for one that stores none. A driver that overrides this must drop the same
    /// statements from `fetchTableDDL` in the same change.
    func fetchCommentDDL(table: String, schema: String?) async throws -> [String] { [] }

    func fetchStandaloneTableDDL(table: String, schema: String?) async throws -> PluginStandaloneTableDDL? { nil }

    func fetchObjectComment(table: String, schema: String?) async throws -> String? {
        try await fetchTableMetadata(table: table, schema: schema).comment
    }

    /// Answers whether `fetchAllIndexes` is a single query rather than the N+1 default below.
    var providesBulkIndexFetch: Bool { false }

    var exportBulkReads: PluginExportBulkReads { [] }

    func fetchAllColumnsForExport(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        try await fetchAllColumns(schema: schema)
    }

    func fetchAllForeignKeysForExport(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        try await fetchAllForeignKeys(schema: schema)
    }

    func fetchAllIndexesForExport(schema: String?) async throws -> [String: [PluginIndexInfo]] {
        try await fetchAllIndexes(schema: schema)
    }

    func fetchAllIndexDDL(schema: String?) async throws -> [String: [String]] { [:] }
    func fetchAllCommentDDL(schema: String?) async throws -> [String: [String]] { [:] }
    func fetchAllDependentSequences(schema: String?) async throws -> [String: [PluginSequenceInfo]] { [:] }
    func fetchAllDependentTypes(schema: String?) async throws -> [String: [PluginEnumTypeInfo]] { [:] }
    func fetchAllTableDDL(schema: String?) async throws -> [String: String] { [:] }
    func fetchAllTableInheritance(schema: String?) async throws -> [String: PluginTableInheritance] { [:] }
    func rowSource(of qualifiedName: String, excludingDescendants descendants: [String]?) -> PluginRowSource? { nil }

    // One read per table. A driver with a schema-wide query overrides it.
    func fetchAllIndexes(schema: String?) async throws -> [String: [PluginIndexInfo]] {
        let tables = try await fetchTables(schema: schema)
        try PluginCatalogNameCollision.requireDistinctSpellings(tables.map(\.name))
        var result: [String: [PluginIndexInfo]] = [:]
        for table in tables {
            try Task.checkCancellation()
            let indexes = try await fetchIndexes(table: table.name, schema: schema)
            if !indexes.isEmpty { result[table.name] = indexes }
        }
        return result
    }

    /// Answers whether `fetchAllTableMetadata` is a single query rather than the N+1 default below.
    var providesBulkTableMetadataFetch: Bool { false }

    // One read per table. A table whose metadata cannot be read is left out: one unreadable table is not a reason to
    // lose the rest.
    func fetchAllTableMetadata(schema: String?) async throws -> [String: PluginTableMetadata] {
        let tables = try await fetchTables(schema: schema)
        try PluginCatalogNameCollision.requireDistinctSpellings(tables.map(\.name))
        var result: [String: PluginTableMetadata] = [:]
        for table in tables {
            try Task.checkCancellation()
            guard let metadata = try? await fetchTableMetadata(table: table.name, schema: schema) else { continue }
            result[table.name] = metadata
        }
        return result
    }

    func fetchAllDatabaseMetadata() async throws -> [PluginDatabaseMetadata] {
        let dbs = try await fetchDatabases()
        var result: [PluginDatabaseMetadata] = []
        for db in dbs {
            try Task.checkCancellation()
            do {
                result.append(try await fetchDatabaseMetadata(db))
            } catch {
                result.append(PluginDatabaseMetadata(name: db))
            }
        }
        return result
    }

    func fetchDependentTypes(table: String, schema: String?) async throws -> [(name: String, labels: [String])] { [] }
    func fetchDependentSequences(table: String, schema: String?) async throws -> [(name: String, ddl: String)] { [] }

    func createDatabaseFormSpec() async throws -> PluginCreateDatabaseFormSpec? { nil }

    func createDatabase(_ request: PluginCreateDatabaseRequest) async throws {
        throw NSError(
            domain: "PluginDatabaseDriver",
            code: -1,
            userInfo: [NSLocalizedDescriptionKey: "Create database is not supported by this driver"]
        )
    }

    func createTableFormSpec(schema: String?) -> PluginCreateTableFormSpec? { nil }

    func createTableStatements(for request: PluginCreateTableRequest, schema: String?) throws -> [String] {
        throw PluginCreateTableFormError(message: String(localized: "This database has no Create Table form"))
    }

    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws {
        throw PluginDriverUnsupportedOperation.renameTable
    }

    func renameDatabase(name: String, to newName: String) async throws {
        throw PluginDriverUnsupportedOperation.renameDatabase
    }

    func renameSchema(name: String, to newName: String) async throws {
        throw PluginDriverUnsupportedOperation.renameSchema
    }

    func documentWriteStatement(_ write: PluginDocumentWrite) throws -> String? {
        throw PluginDriverUnsupportedOperation.writeDocument
    }

    func executeDocumentWrite(_ write: PluginDocumentWrite) async throws {
        throw PluginDriverUnsupportedOperation.writeDocument
    }

    func fetchDocument(table: String, schema: String?, locator: String) async throws -> String? {
        throw PluginDriverUnsupportedOperation.writeDocument
    }

    func buildLocatorQuery(table: String, schema: String?, locators: [String], columns: [String]) -> String? { nil }

    func dropDatabase(name: String) async throws {
        throw NSError(domain: "PluginDatabaseDriver", code: -1,
                      userInfo: [NSLocalizedDescriptionKey: "Drop database is not supported by this driver"])
    }

    func dropSchema(name: String) async throws {
        throw NSError(domain: "PluginDatabaseDriver", code: -1,
                      userInfo: [NSLocalizedDescriptionKey: "Drop schema is not supported by this driver"])
    }

    func switchDatabase(to database: String) async throws {
        throw NSError(
            domain: "TableProPluginKit",
            code: -1,
            userInfo: [NSLocalizedDescriptionKey: "This driver does not support database switching"]
        )
    }

    var currentDatabase: String? { nil }

    func buildBrowseQuery(table: String, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int) -> String? { nil }
    func buildFilteredQuery(table: String, filters: [(column: String, op: String, value: String)], logicMode: String, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int) -> String? { nil }
    func buildFilteredQuery(table: String, schema: String?, filters: [(column: String, op: String, value: String)], logicMode: String, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int) -> String? {
        buildFilteredQuery(table: table, filters: filters, logicMode: logicMode, sortColumns: sortColumns, columns: columns, limit: limit, offset: offset)
    }
    func buildFilteredQuery(table: String, schema: String?, filters: [(column: String, op: String, value: String)], logicMode: String, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int, columnKinds: [String: PluginColumnKind]) -> String? {
        buildFilteredQuery(table: table, schema: schema, filters: filters, logicMode: logicMode, sortColumns: sortColumns, columns: columns, limit: limit, offset: offset)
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
        buildFilteredQuery(
            table: table,
            schema: schema,
            filters: queryFilters.asTuples,
            logicMode: logicMode,
            sortColumns: sortColumns,
            columns: columns,
            limit: limit,
            offset: offset,
            columnKinds: columnKinds
        )
    }
    func fetchFilteredRowCount(table: String, filters: [(column: String, op: String, value: String)], logicMode: String) async throws -> Int? { nil }
    func fetchFilteredRowCount(table: String, queryFilters: [PluginQueryFilter], logicMode: String) async throws -> Int? {
        try await fetchFilteredRowCount(table: table, filters: queryFilters.asTuples, logicMode: logicMode)
    }
    func fetchExactRowCount(table: String, schema: String?, filters: [(column: String, op: String, value: String)], logicMode: String) async throws -> Int? {
        try await fetchFilteredRowCount(table: table, filters: filters, logicMode: logicMode)
    }
    func fetchExactRowCount(table: String, schema: String?, queryFilters: [PluginQueryFilter], logicMode: String) async throws -> Int? {
        try await fetchExactRowCount(table: table, schema: schema, filters: queryFilters.asTuples, logicMode: logicMode)
    }
    func generateStatements(table: String, columns: [String], primaryKeyColumns: [String], changes: [PluginRowChange], insertedRowData: [Int: [PluginCellValue]], deletedRowIndices: Set<Int>, insertedRowIndices: Set<Int>) -> [(statement: String, parameters: [PluginCellValue])]? { nil }
    func generateStatements(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], changes: [PluginRowChange], insertedRowData: [Int: [PluginCellValue]], deletedRowIndices: Set<Int>, insertedRowIndices: Set<Int>) -> [(statement: String, parameters: [PluginCellValue])]? {
        generateStatements(
            table: table, columns: columns, primaryKeyColumns: primaryKeyColumns, changes: changes,
            insertedRowData: insertedRowData, deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices
        )
    }
    func generateRowWrites(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], changes: [PluginRowChange], insertedRowData: [Int: [PluginCellValue]], deletedRowIndices: Set<Int>, insertedRowIndices: Set<Int>) throws -> [PluginRowWrite]? {
        guard let statements = generateStatements(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns, changes: changes,
            insertedRowData: insertedRowData, deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices
        ) else { return nil }
        let writtenRows = changes.compactMap { change -> Int? in
            let rowIndex = change.rowIndex
            let solo = generateStatements(
                table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns,
                changes: [change],
                insertedRowData: insertedRowData[rowIndex].map { [rowIndex: $0] } ?? [:],
                deletedRowIndices: deletedRowIndices.contains(rowIndex) ? [rowIndex] : [],
                insertedRowIndices: insertedRowIndices.contains(rowIndex) ? [rowIndex] : []
            )
            return solo?.isEmpty == false ? rowIndex : nil
        }
        return statements.enumerated().map { offset, statement in
            PluginRowWrite(
                statement: statement.statement,
                parameters: statement.parameters,
                rowIndices: offset == 0 ? writtenRows : []
            )
        }
    }
    func generateRowWrites(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], changes: [PluginRowChange], insertedRowData: [Int: [PluginCellValue]], deletedRowIndices: Set<Int>, insertedRowIndices: Set<Int>, context: PluginRowWriteContext) throws -> [PluginRowWrite]? {
        try generateRowWrites(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns, changes: changes,
            insertedRowData: insertedRowData, deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices
        )
    }
    func generateIdentityPreservingInsert(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], rows: [[PluginCellValue]]) -> [(statement: String, parameters: [PluginCellValue])]? { nil }
    func generateIdentityPreservingInsert(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], rows: [[PluginCellValue]], absentCells: [Int: Set<Int>]) -> [(statement: String, parameters: [PluginCellValue])]? {
        generateIdentityPreservingInsert(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns, rows: rows
        )
    }
    func generateIdentityPreservingInsert(table: String, schema: String?, columns: [String], primaryKeyColumns: [String], rows: [[PluginCellValue]], absentCells: [Int: Set<Int>], context: PluginRowWriteContext) -> [(statement: String, parameters: [PluginCellValue])]? {
        generateIdentityPreservingInsert(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns, rows: rows,
            absentCells: absentCells
        )
    }

    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String? { nil }
    func generateModifyColumnSQL(table: String, oldColumn: PluginColumnDefinition, newColumn: PluginColumnDefinition) -> String? { nil }
    func generateDropColumnSQL(table: String, columnName: String) -> String? { nil }
    func generateAddIndexSQL(table: String, index: PluginIndexDefinition) -> String? { nil }
    func generateDropIndexSQL(table: String, indexName: String) -> String? { nil }
    func generateModifyIndexSQL(table: String, oldIndexName: String, newIndex: PluginIndexDefinition) -> String? { nil }
    func generateAddForeignKeySQL(table: String, fk: PluginForeignKeyDefinition) -> String? { nil }
    func generateDropForeignKeySQL(table: String, constraintName: String) -> String? { nil }
    func generateAddCheckConstraintSQL(table: String, constraint: PluginCheckConstraintDefinition) -> String? { nil }
    func generateDropCheckConstraintSQL(table: String, constraintName: String) -> String? { nil }
    func generateRenameCheckConstraintSQL(table: String, from oldName: String, to newName: String) -> String? { nil }
    func generateModifyPrimaryKeySQL(table: String, oldColumns: [String], newColumns: [String], constraintName: String?) -> [String]? { nil }
    func generateMoveColumnSQL(table: String, column: PluginColumnDefinition, afterColumn: String?) -> String? { nil }

    func generateDropColumnSQL(table: String, schema: String?, columnName: String) -> String? {
        generateDropColumnSQL(table: table, columnName: columnName)
    }

    func generateAddIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String? {
        generateAddIndexSQL(table: table, index: index)
    }

    func generateDropIndexSQL(table: String, schema: String?, indexName: String) -> String? {
        generateDropIndexSQL(table: table, indexName: indexName)
    }

    func generateDropIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String? {
        generateDropIndexSQL(table: table, schema: schema, indexName: index.name)
    }

    func generateModifyIndexSQL(
        table: String,
        schema: String?,
        oldIndexName: String,
        newIndex: PluginIndexDefinition
    ) -> String? {
        generateModifyIndexSQL(table: table, oldIndexName: oldIndexName, newIndex: newIndex)
    }

    func generateAddForeignKeySQL(table: String, schema: String?, fk: PluginForeignKeyDefinition) -> String? {
        generateAddForeignKeySQL(table: table, fk: fk)
    }

    func generateDropForeignKeySQL(table: String, schema: String?, constraintName: String) -> String? {
        generateDropForeignKeySQL(table: table, constraintName: constraintName)
    }

    func generateAddCheckConstraintSQL(
        table: String,
        schema: String?,
        constraint: PluginCheckConstraintDefinition
    ) -> String? {
        generateAddCheckConstraintSQL(table: table, constraint: constraint)
    }

    func generateDropCheckConstraintSQL(table: String, schema: String?, constraintName: String) -> String? {
        generateDropCheckConstraintSQL(table: table, constraintName: constraintName)
    }

    func generateRenameCheckConstraintSQL(
        table: String,
        schema: String?,
        from oldName: String,
        to newName: String
    ) -> String? {
        generateRenameCheckConstraintSQL(table: table, from: oldName, to: newName)
    }

    func generateModifyPrimaryKeySQL(
        table: String,
        schema: String?,
        oldColumns: [String],
        newColumns: [String],
        constraintName: String?
    ) -> [String]? {
        generateModifyPrimaryKeySQL(
            table: table, oldColumns: oldColumns, newColumns: newColumns, constraintName: constraintName
        )
    }

    func generateColumnReorderPlan(
        table: String,
        schema: String?,
        columns: [PluginColumnDefinition],
        desiredOrder: [String]
    ) async throws -> PluginColumnReorderPlan? { nil }

    func generateTableRebuildPlan(
        table: String,
        schema: String?,
        respecification: PluginTableRespecification
    ) async throws -> PluginColumnReorderPlan? { nil }

    func columnReorderSchemaFingerprint(table: String, schema: String?) async throws -> String? { nil }

    func schemaChangeToken() async throws -> String? { nil }

    var unsupportedStructureColumnFields: Set<StructureColumnField> { [] }
    var unsupportedIndexTypes: Set<String> { [] }
    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? { nil }

    func reviewSchemaChange(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation]
    ) async throws -> PluginSchemaChangeReview {
        PluginSchemaChangeReview()
    }

    func schemaChangeRefusalBeforeWriting(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation],
        review: PluginSchemaChangeReview
    ) async throws -> String? {
        nil
    }

    func schemaChangeShortfallAfterWriting(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation],
        review: PluginSchemaChangeReview
    ) async throws -> String? {
        nil
    }

    func tableDefinitionDidChange(table: String, schema: String?) {}

    var checkConstraintRefusal: String? { nil }

    func generateCreateTableSQL(definition: PluginCreateTableDefinition) -> String? { nil }

    func generateCreateTableStatements(definition: PluginCreateTableDefinition) -> [String]? {
        generateCreateTableSQL(definition: definition).map { [$0] }
    }

    func generateCreateTableStatements(definition: PluginCreateTableDefinition, schema: String?) -> [String]? {
        generateCreateTableStatements(definition: definition)
    }

    func generateColumnDefinitionSQL(column: PluginColumnDefinition) -> String? { nil }
    func generateIndexDefinitionSQL(index: PluginIndexDefinition, tableName: String?) -> String? { nil }
    func generateForeignKeyDefinitionSQL(fk: PluginForeignKeyDefinition) -> String? { nil }

    func truncateTableStatements(table: String, schema: String?, cascade: Bool) -> [String]? { nil }
    func dropObjectStatement(name: String, objectType: String, schema: String?, cascade: Bool) -> String? { nil }
    func foreignKeyDisableStatements() -> [String]? { nil }
    func foreignKeyEnableStatements() -> [String]? { nil }
    func rowUpdateStatement(table: String, assignments: String, predicate: String) -> String? { nil }
    func rowDeleteStatement(table: String, predicate: String?) -> String? { nil }
    func createSchemaStatement(name: String) -> String? { nil }

    func createSchemaStatements(_ definition: PluginSchemaDefinition) -> [String]? { nil }
    func renameSchemaStatements(name: String, to newName: String) -> [String]? { nil }

    func alterSchemaStatements(
        from current: PluginSchemaDetails,
        to target: PluginSchemaDefinition
    ) -> [String]? { nil }

    func fetchSchemaDetails(name: String) async throws -> PluginSchemaDetails? { nil }

    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        nil
    }

    func refreshMaterializedViewStatement(name: String, schema: String?, concurrently: Bool) -> String? { nil }

    func concurrentRefreshAvailability(
        materializedView: String,
        schema: String?
    ) async throws -> PluginConcurrentRefreshAvailability? {
        nil
    }

    func fetchViewRowEditing(view: String, schema: String?) async throws -> PluginViewRowEditing? { nil }

    func primaryKeyNamesOneRow(table: String, schema: String?) async throws -> Bool { true }

    func fetchSequenceDetails(sequence: String, schema: String?) async throws -> PluginSequenceDetails? { nil }

    func sequenceNextValueStatement(
        for sequence: PluginSequenceDetails,
        nextValue: PluginSequenceNextValue
    ) -> String? {
        nil
    }

    func alterSequenceStatement(
        for sequence: PluginSequenceDetails,
        settings: PluginSequenceSettings
    ) -> String? {
        nil
    }

    func supportedMaintenanceOperations() -> [String]? { nil }
    func maintenanceStatements(operation: String, table: String?, schema: String?, options: [String: String]) -> [String]? { nil }

    /// Lifts a driver that answers only the older name list into descriptors, so an already-built
    /// plugin keeps exactly the behaviour it had. `PluginMaintenanceOperation.lifting` says what that
    /// is, and is where the rule is asserted.
    func maintenanceOperations() -> [PluginMaintenanceOperation]? {
        supportedMaintenanceOperations().map(PluginMaintenanceOperation.lifting)
    }

    func buildExplainQuery(_ sql: String) -> String? { nil }

    func explainPlan(statement: String, variantId: String) async throws -> PluginQueryResult {
        throw PluginDriverUnsupportedOperation.explainPlan
    }

    func injectRowLimit(_ sql: String, limit: Int) -> String? { nil }

    func windowedStatement(_ statement: String, columns: [String], limit: Int, offset: Int) -> String? { nil }

    func createViewTemplate() -> String? { nil }
    func editViewFallbackTemplate(viewName: String) -> String? { nil }
    func createSequenceTemplate() -> String? { nil }
    func castColumnToText(_ column: String) -> String { column }
    func allTablesMetadataSQL(schema: String?) -> String? { nil }
    func defaultExportQuery(table: String) -> String? { nil }
    func defaultExportQuery(table: String, schema: String?) -> String? { defaultExportQuery(table: table) }

    func quoteIdentifier(_ name: String) -> String {
        PluginSQLQuoting.identifier(name)
    }

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? { nil }

    // A driver built before the context overload ignores every field, so a read-only mode, a statement policy or a
    // catalog pin it was asked for would silently not happen.
    func executeBoundedQuery(
        query: String,
        rowCap: Int,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult? {
        guard !context.enforcesReadOnly, !context.readOnly, !context.readsCatalog,
              context.allowsDestructive, context.allowsServerCode
        else { return nil }
        return try await executeBoundedQuery(query: query, rowCap: rowCap)
    }

    func executeBatch(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginBatchResult? {
        nil
    }

    func executeBatch(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginBatchResult? {
        try await executeBatch(query: query, rowCap: rowCap, parameters: parameters)
    }

    func executeStatements(_ statements: [PluginBatchStatement]) async throws -> [PluginBatchStatementOutcome]? {
        nil
    }

    func copyFromStandardInput(
        statement: String,
        rows: PluginCopyData,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        throw PluginDriverUnsupportedOperation.copyFromStandardInput
    }

    /// The bounded read for a driver whose `streamRows` yields rows as they arrive and whose
    /// producer stops when its consumer does. Opt in by returning this from `executeBoundedQuery`.
    ///
    /// The second half of that precondition is the one that gets missed. Terminating the stream
    /// only cancels the task `streamRows` created, so the producer has to be reachable from it and
    /// has to poll: a producer in a nested unstructured `Task {}` never sees the cancel, because a
    /// plain `Task {}` inherits context but is not a child, and a synchronous C paging loop with no
    /// cancellation check never sees it either. A driver that gets this wrong returns early while
    /// its connection stays busy pulling the rest of the result, which is worse than not opting in.
    func boundedQueryFromStream(query: String, rowCap: Int) async throws -> PluginQueryResult {
        try await PluginBoundedStream.collect(
            streamRows(query: query),
            rowCap: rowCap,
            startedAt: Date()
        )
    }

    // Needs the same of `streamRows(query:context:)`.
    func boundedQueryFromStream(
        query: String,
        rowCap: Int?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await PluginBoundedStream.collect(
            streamRows(query: query, context: context),
            rowCap: rowCap,
            byteLimit: context.resultByteLimit,
            startedAt: Date()
        )
    }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        try await execute(query: query)
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await PluginParameterBinder.withHostContext(context) {
            try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        }
    }

    var providesColumnBatchSink: Bool { false }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let result = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters, context: context)
        sink.append(result: result)
        return PluginSinkedResult(from: result)
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await PluginParameterBinder.withHostContext(context) {
            try await executeParameterized(query: query, parameters: parameters)
        }
    }

    func streamExportRows(query: String) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        streamExportRows(query: query, context: PluginStatementContext())
    }

    func streamExportRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        PluginExportStreamElement.wrapping(streamRows(query: query, context: context))
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamRows(query: query)
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        AsyncThrowingStream { continuation in
            let producer = Task {
                do {
                    try Task.checkCancellation()
                    let result = try await self.execute(query: query)
                    var header = PluginStreamHeader(
                        columns: result.columns,
                        columnTypeNames: result.columnTypeNames
                    )
                    if result.isTruncated { header.rowLimit = result.rows.count }
                    continuation.yield(.header(header))
                    if !result.rows.isEmpty {
                        continuation.yield(.rows(result.rows))
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            // An unstructured task is no child of the consumer, so its cancel reaches execute only through here.
            continuation.onTermination = { @Sendable _ in producer.cancel() }
        }
    }

    func escapeStringLiteral(_ value: String) -> String {
        PluginSQLQuoting.stringLiteralBody(value)
    }

    func fetchSessionContexts() async throws -> [PluginSessionContext]? { nil }

    func switchSessionContext(id: String, to value: String) async throws {}

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        guard !parameters.isEmpty else {
            return try await execute(query: query)
        }
        let kinds = PluginParameterBinder.hostParameterKinds
        let sql = try PluginParameterBinder.bind(
            query,
            literals: parameters.enumerated().map { index, value in
                sqlLiteral(for: value, kind: kinds.flatMap { $0.indices.contains(index) ? $0[index] : nil })
            },
            style: parameterStyle,
            features: literalFeatures
        )
        return try await execute(query: sql)
    }

    func sqlLiteral(for value: PluginCellValue) -> String {
        sqlLiteral(for: value, kind: nil)
    }

    // A nil kind is a value nobody typed, such as a grid cell, whose text the host wrote: number-shaped text is a number.
    func sqlLiteral(for value: PluginCellValue, kind: PluginColumnKind?) -> String {
        switch value {
        case .null:
            return "NULL"
        case .text(let s):
            guard let kind else { return escapedParameterValue(s) }
            return typedParameterValue(s, kind: kind)
        case .bytes(let data):
            var hex = "X'"
            hex.reserveCapacity(2 + data.count * 2 + 1)
            for byte in data {
                hex.append(String(format: "%02X", byte))
            }
            hex.append("'")
            return hex
        }
    }

    func escapedParameterValue(_ value: String) -> String {
        // No numeric column reads as `00123` or `-007`, so that text is a code or a zip and stays a string.
        if Self.isNumericLiteral(value), !opensWithPaddingZero(value) {
            return value
        }
        return PluginSQLQuoting.stringLiteral(value, escapes: PluginSQLQuoting.Escapes(features: literalFeatures))
    }

    static func isNumericLiteral(_ value: String) -> Bool {
        PluginNumericLiteral.isValid(value)
    }

    // Text the server cannot read as the declared number or boolean is sent as a string, for the server to refuse.
    func typedParameterValue(_ value: String, kind: PluginColumnKind) -> String {
        switch kind {
        case .integer, .decimal:
            if PluginSQLLiteral.isNumericLiteral(value, kind: kind) { return value }
        case .boolean:
            switch PluginSQLLiteral.booleanSynonym(for: value, kind: kind) {
            case .isTrue: return "TRUE"
            case .isFalse: return "FALSE"
            case nil: break
            }
        case .text, .other:
            break
        }
        return PluginSQLQuoting.stringLiteral(value, escapes: PluginSQLQuoting.Escapes(features: literalFeatures))
    }

    func executeUserQuery(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginQueryResult {
        let raw: PluginQueryResult
        if let parameters {
            raw = try await executeParameterized(query: query, parameters: parameters)
        } else {
            raw = try await execute(query: query)
        }
        guard let cap = rowCap, cap > 0, raw.rows.count > cap else {
            return raw
        }
        return PluginBoundedStream.trimmed(raw, rowCap: cap, byteLimit: nil)
    }
}

extension PluginDatabaseDriver {
    // The host's reading of the session first. A driver called without one falls back to its own answer, with what
    // the session reported winning: MySQL's NO_BACKSLASH_ESCAPES turns the escape off for the connection.
    var literalFeatures: SQLLexicalFeatures {
        if let features = PluginParameterBinder.hostFeatures { return features }
        var backslash = requiresBackslashEscapingInLiterals
        if let state = sessionLexicalState, state.determined.contains(.backslashEscapesInSingleQuotes) {
            backslash = state.enabled.contains(.backslashEscapesInSingleQuotes)
        }
        return backslash ? [.backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes] : []
    }
}

// `007`, `-0042`: an integer part that opens with 0 and goes on with another digit.
private func opensWithPaddingZero(_ value: String) -> Bool {
    let unsigned = value.unicodeScalars.drop { $0 == "-" || $0 == "+" }
    guard unsigned.first == "0", let next = unsigned.dropFirst().first else { return false }
    return ("0"..."9").contains(next)
}
