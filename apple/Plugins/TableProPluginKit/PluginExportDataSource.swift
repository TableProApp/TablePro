import Foundation

public protocol PluginExportDataSource: AnyObject, Sendable {
    var databaseTypeId: String { get }
    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error>
    func streamExportRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginExportStreamElement, Error>
    func streamExportRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginExportStreamElement, Error>
    func fetchTableDDL(table: String, databaseName: String) async throws -> String
    func execute(query: String) async throws -> PluginQueryResult
    func quoteIdentifier(_ identifier: String) -> String
    func escapeStringLiteral(_ value: String) -> String
    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int?
    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo]
    func fetchDependentTypes(table: String, databaseName: String) async throws -> [PluginEnumTypeInfo]
    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo]
    func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]]
    func fetchForeignKeys(table: String, databaseName: String) async throws -> [PluginForeignKeyInfo]
    func fetchAllForeignKeys(databaseName: String) async throws -> [String: [PluginForeignKeyInfo]]
    var tableDDLIncludesForeignKeys: Bool { get }

    // The group reads that answer each table as its own read does; any other is read table by table.
    var bulkReads: PluginExportBulkReads { get }
    func fetchAllIndexes(databaseName: String) async throws -> [String: [PluginIndexInfo]]
    func fetchAllIndexDDL(databaseName: String) async throws -> [String: [String]]
    func fetchAllCommentDDL(databaseName: String) async throws -> [String: [String]]
    func fetchAllDependentSequences(databaseName: String) async throws -> [String: [PluginSequenceInfo]]
    func fetchAllDependentTypes(databaseName: String) async throws -> [String: [PluginEnumTypeInfo]]
    // `fetchTableDDL` for the tables of the schema the driver answers from one snapshot; a table left out is read alone.
    func fetchAllTableDDL(databaseName: String) async throws -> [String: String]
    // Mirrors `PluginDatabaseDriver.fetchAllTableInheritance`.
    func fetchAllTableInheritance(databaseName: String) async throws -> [String: PluginTableInheritance]
    // `streamRows(for:)` without the rows these descendants hold, for a dump that writes them into their own tables,
    // where a parent read whole would load them twice; nil leaves out every descendant. The default reads every row.
    func streamRows(
        for object: PluginExportTable,
        excludingDescendants descendants: [PluginExportTable]?
    ) -> AsyncThrowingStream<PluginStreamElement, Error>

    /// Mirrors `PluginDatabaseDriver.fetchIndexDDL` for the export side: the `CREATE INDEX`
    /// statements this table needs that `fetchTableDDL` does not already declare.
    func fetchIndexDDL(table: String, databaseName: String) async throws -> [String]

    // `PluginDatabaseDriver.fetchForeignKeyDDL` for the export side.
    func fetchForeignKeyDDL(table: String, databaseName: String) async throws -> [String]?

    /// Mirrors `PluginDatabaseDriver.fetchCommentDDL` for the export side: the `COMMENT` statements
    /// that reattach this relation's comment and its column comments, which `fetchTableDDL` does not
    /// declare.
    func fetchCommentDDL(table: String, databaseName: String) async throws -> [String]

    /// The CREATE statement for any exportable object, routines, triggers, views and user types
    /// included. One method rather than one per kind, because the caller already knows the kind and
    /// every driver answers the same question: what would recreate this.
    func fetchObjectDDL(_ object: PluginExportTable) async throws -> String

    /// A sequence chosen on its own, as its listing reads it, for what its DDL text cannot say: whether it is an
    /// identity, its owner and its position. Nil by default, which leaves the DDL text to say everything.
    func fetchSequence(_ object: PluginExportTable) async throws -> PluginSequenceInfo?

    /// `ddl` as a script written for this engine's own client, with each statement in it ended the way that client
    /// ends one.
    ///
    /// A trailing `;` is not that everywhere. SQL*Plus reads a PL/SQL unit until a line holding only `/`, so a
    /// procedure written with only its `;` swallows every statement after it, and the mysql client ends a statement
    /// at the first `;`, so a routine body has to sit inside a `DELIMITER` block. The export cannot tell a unit from
    /// a plain statement without the engine's grammar, which the host has. The default appends a `;` when `ddl`
    /// does not already end in one.
    func scriptText(for ddl: String) -> String

    /// How this engine's own client reads a script, so a dump is written the way it is read back. SQL Server's
    /// client ends a batch at a line holding only `GO` (``SQLLexicalFeatures/batchSeparatorLines``) and refuses a
    /// view, a routine or a trigger that is not the first statement of its batch. Empty by default, which writes a
    /// script of `;`-terminated statements.
    var lexicalFeatures: SQLLexicalFeatures { get }

    /// The GRANT statements that recreate one principal's privileges, rendered by the engine's own
    /// grant builder. `host` is the MySQL-style host part, which is what separates two principals
    /// that share a name. Empty on an engine with no principal management.
    func fetchGrantStatements(principal: String, host: String?) async throws -> [String]

    /// Whether this engine accepts a `CASCADE` clause on a `DROP`. PostgreSQL takes it and drops
    /// dependent objects with it; SQLite, SQL Server, ClickHouse and Trino have no such clause and
    /// reject the statement outright; MySQL parses it and does nothing. Defaults to false, which is
    /// the answer that is never a syntax error.
    var supportsCascadeDrop: Bool { get }

    /// The engine's own DROP for an object. Only the driver knows that PostgreSQL's `DROP TRIGGER`
    /// takes an `ON <table>` clause and MySQL's does not, or that MySQL has no `DROP ROUTINE` at
    /// all. Nil means the caller should fall back to its own generic shape.
    func dropStatement(for object: PluginExportTable) -> String?

    /// The object's rows, narrowed to its `rowScope`. Reading the whole object is what the default
    /// does, so a format that has not adopted row scope keeps behaving as it did.
    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error>

    /// Mirrors `PluginDatabaseDriver.openSessionScope(for:)` on the session the export reads from.
    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope?
    func closeSessionScope(_ scope: PluginSessionScope) async throws

    /// Mirrors the driver's creation scopes for a routine, trigger or event. Nil for every other kind.
    func fetchCreationScope(_ object: PluginExportTable) async throws -> PluginStatementScope?

    func fetchIndexes(table: String, databaseName: String) async throws -> [PluginIndexInfo]

    // Nil where the engine stores no comment on this kind of object, without asking the server.
    func fetchObjectComment(_ object: PluginExportTable) async throws -> String?
}

public extension PluginExportDataSource {
    func streamExportRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        PluginExportStreamElement.wrapping(streamRows(table: table, databaseName: databaseName))
    }

    func streamExportRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        PluginExportStreamElement.wrapping(streamRows(for: object))
    }

    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo] { [] }
    func fetchDependentTypes(table: String, databaseName: String) async throws -> [PluginEnumTypeInfo] { [] }
    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] { [] }
    func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] { [:] }
    func fetchForeignKeys(table: String, databaseName: String) async throws -> [PluginForeignKeyInfo] { [] }
    func fetchAllForeignKeys(databaseName: String) async throws -> [String: [PluginForeignKeyInfo]] { [:] }

    /// Mirrors `PluginDatabaseDriver.tableDDLIncludesForeignKeys` for the export side: `true` means
    /// `fetchTableDDL` already declares them, so a format that defers foreign keys must not add
    /// them a second time.
    var tableDDLIncludesForeignKeys: Bool { false }

    var bulkReads: PluginExportBulkReads { [] }
    func fetchAllIndexes(databaseName: String) async throws -> [String: [PluginIndexInfo]] { [:] }
    func fetchAllIndexDDL(databaseName: String) async throws -> [String: [String]] { [:] }
    func fetchAllCommentDDL(databaseName: String) async throws -> [String: [String]] { [:] }
    func fetchAllDependentSequences(databaseName: String) async throws -> [String: [PluginSequenceInfo]] { [:] }
    func fetchAllDependentTypes(databaseName: String) async throws -> [String: [PluginEnumTypeInfo]] { [:] }
    func fetchAllTableDDL(databaseName: String) async throws -> [String: String] { [:] }
    func fetchAllTableInheritance(databaseName: String) async throws -> [String: PluginTableInheritance] { [:] }

    func streamRows(
        for object: PluginExportTable,
        excludingDescendants descendants: [PluginExportTable]?
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamRows(for: object)
    }

    func fetchIndexDDL(table: String, databaseName: String) async throws -> [String] { [] }

    func fetchForeignKeyDDL(table: String, databaseName: String) async throws -> [String]? { nil }

    func fetchCommentDDL(table: String, databaseName: String) async throws -> [String] { [] }

    func fetchObjectDDL(_ object: PluginExportTable) async throws -> String {
        try await fetchTableDDL(table: object.name, databaseName: object.databaseName)
    }

    func fetchSequence(_ object: PluginExportTable) async throws -> PluginSequenceInfo? { nil }

    func scriptText(for ddl: String) -> String {
        ddl.hasSuffix(";") ? ddl : ddl + ";"
    }

    var lexicalFeatures: SQLLexicalFeatures { [] }

    func fetchGrantStatements(principal: String, host: String?) async throws -> [String] { [] }

    var supportsCascadeDrop: Bool { false }

    func dropStatement(for object: PluginExportTable) -> String? { nil }

    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamRows(table: object.name, databaseName: object.databaseName)
    }

    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? { nil }

    func closeSessionScope(_ scope: PluginSessionScope) async throws {}

    func fetchCreationScope(_ object: PluginExportTable) async throws -> PluginStatementScope? { nil }

    func fetchIndexes(table: String, databaseName: String) async throws -> [PluginIndexInfo] { [] }

    func fetchObjectComment(_ object: PluginExportTable) async throws -> String? { nil }
}
