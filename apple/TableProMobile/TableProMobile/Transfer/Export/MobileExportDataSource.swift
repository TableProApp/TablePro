import Foundation
import os
import TableProDatabase
import TableProModels
import TableProPluginKit
import TableProQuery
import TableProSQLQuoting

// The iOS counterpart of macOS `ExportDataSourceAdapter`: the engine's catalog answers every question about an object,
// and the driver streams its rows.
nonisolated final class MobileExportDataSource: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId: String

    private let catalog: any MobileExportCatalog
    private let driver: any DatabaseDriver
    private let databaseType: DatabaseType
    private let readOnly: Bool
    private let skipsSnapshotStatements: Bool
    private let unreadableText: UnreadableTextTally
    // From the column reads of this run.
    private let knownStarGaps = OSAllocatedUnfairLock<[CatalogName: StarGaps]>(initialState: [:])

    // What a table's `*` leaves out. `names` are every column to name instead, empty where `*` returns them all;
    // `cutFloats` are the FLOAT columns it returns as six digits.
    private struct StarGaps {
        var names: [String] = []
        var cutFloats: [String] = []
    }

    // `readOnly`: the connection runs at Read-Only. `skipsSnapshotStatements`: the rows are read on the session that
    // holds the user's transaction.
    init(
        catalog: any MobileExportCatalog,
        driver: any DatabaseDriver,
        databaseType: DatabaseType,
        readOnly: Bool,
        skipsSnapshotStatements: Bool = false,
        unreadableText: UnreadableTextTally = UnreadableTextTally(holdsUnreadableText: nil)
    ) {
        self.unreadableText = unreadableText
        self.catalog = catalog
        self.driver = driver
        self.databaseType = databaseType
        self.readOnly = readOnly
        self.skipsSnapshotStatements = skipsSnapshotStatements
        self.databaseTypeId = catalog.databaseTypeId
    }

    // MARK: - Rows

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginExportStreamElement.cells(streamExportRows(table: table, databaseName: databaseName))
    }

    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginExportStreamElement.cells(streamExportRows(for: object))
    }

    func streamExportRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        streamExportRows(for: PluginExportTable(
            name: table, databaseName: databaseName, tableType: "table", schema: nil, kind: .table
        ))
    }

    func streamExportRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        if object.rowScope.isUnrestricted, let documents = catalog.streamExportRows(for: object) {
            return unreadableText.counting(documents, of: object)
        }
        return streamQueriedRows(for: object, from: nil)
    }

    func streamRows(
        for object: PluginExportTable,
        excludingDescendants descendants: [PluginExportTable]?
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let source = catalog.rowSource(
            of: qualifiedName(of: object), excludingDescendants: descendants?.map(qualifiedName(of:))
        )
        guard let source else { return streamRows(for: object) }
        return PluginExportStreamElement.cells(streamQueriedRows(for: object, from: source))
    }

    func fetchAllTableInheritance(databaseName: String) async throws -> [String: PluginTableInheritance] {
        try await catalog.fetchAllTableInheritance(databaseName: databaseName)
    }

    private func streamQueriedRows(
        for object: PluginExportTable,
        from source: PluginRowSource?
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        guard let rows = driver as? any ExportRowStreaming else {
            return MobileExportStreams.failing(DatabaseDriverCapabilityError.unsupported(.exportRows))
        }
        let chosen = object.rowScope.columns
        guard starLeavesGaps else {
            return queriedRows(for: object, from: source, columns: chosen, cutFloats: [], on: rows)
        }
        return DeferredExportRows.opening { [self] in
            let gaps = try await starGaps(of: object)
            guard !chosen.isEmpty else {
                return queriedRows(for: object, from: source, columns: gaps.names, cutFloats: gaps.cutFloats, on: rows)
            }
            let names = Set(chosen.map { CatalogName($0) })
            let cutFloats = gaps.cutFloats.filter { names.contains(CatalogName($0)) }
            return queriedRows(for: object, from: source, columns: chosen, cutFloats: cutFloats, on: rows)
        }
    }

    private func queriedRows(
        for object: PluginExportTable,
        from source: PluginRowSource?,
        columns: [String],
        cutFloats: [String],
        on rows: any ExportRowStreaming
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        let query: String
        do {
            query = try rowsQuery(for: object, from: source, columns: columns, cutFloats: cutFloats)
        } catch {
            return MobileExportStreams.failing(error)
        }
        return unreadableText.counting(
            PluginExportStreamElement.wrapping(rows.exportRows(query: query, readOnly: readOnly)),
            of: object
        )
    }

    private var starLeavesGaps: Bool {
        databaseType == .mysql || databaseType == .mariadb || databaseType == .tidb
    }

    // Asked of the driver, whose `SHOW FULL COLUMNS` DBLE, MyCat and ShardingSphere-Proxy answer where their
    // INFORMATION_SCHEMA does not. A failed read fails the table's export, so no file is written with a column missing.
    private func starGaps(of object: PluginExportTable) async throws -> StarGaps {
        let key = Self.columnNamesKey(table: object.name, databaseName: object.databaseName)
        if let known = knownStarGaps.withLock({ $0[key] }) { return known }
        let columns = try await driver.fetchColumns(table: object.name, schema: container(of: object))
        let gaps = StarGaps(
            names: SQLBuilder.namesEveryColumn(columns) ? columns.map(\.name) : [],
            cutFloats: FilterColumnKind.cutFloatNames(columns, databaseType: databaseType)
        )
        knownStarGaps.withLock { $0[key] = gaps }
        return gaps
    }

    // A catalog describes the permanent table where the session has a temporary one of its name, so a table whose `*`
    // leaves something out is read again through the driver.
    private func rememberTablesReadByStar(_ columnsByTable: [String: [PluginColumnInfo]], databaseName: String) {
        guard starLeavesGaps else { return }
        knownStarGaps.withLock { known in
            for (table, columns) in columnsByTable where !columns.isEmpty && !columns.contains(where: {
                $0.isInvisible == true || MySQLFloatColumn.isCut(typeName: $0.dataType)
            }) {
                known[Self.columnNamesKey(table: table, databaseName: databaseName)] = StarGaps()
            }
        }
    }

    private static func columnNamesKey(table: String, databaseName: String) -> CatalogName {
        CatalogName("\(databaseName)\u{1F}\(table)")
    }

    // The engine's own statement when it has one; otherwise the `columns` of the object by its qualified name, or `*`
    // with none, narrowed to the row scope the way the macOS adapter narrows it. `source` replaces that name, and the
    // engine's statement. The whole values of `cutFloats` come last, where the driver takes them out of the result.
    func rowsQuery(
        for object: PluginExportTable,
        from source: PluginRowSource? = nil,
        columns selected: [String]? = nil,
        cutFloats: [String] = []
    ) throws -> String {
        let scope = object.rowScope
        let selected = selected ?? scope.columns
        if scope.isUnrestricted, source == nil, selected.isEmpty, let custom = catalog.rowsQuery(for: object) {
            return custom
        }
        guard databaseType.speaksSQL else {
            throw PluginExportError.exportFailed(String(
                format: String(localized: "%@ cannot be narrowed to some rows or columns, because this database has no SQL."),
                object.name
            ))
        }
        let columns = selected.isEmpty ? ["*"] : selected.map { catalog.quoteIdentifier($0) }
        let wholeFloats = SQLBuilder.wholeFloatItems(cutFloats, for: databaseType)
        let projection = (columns + object.addedSelectItems + wholeFloats).joined(separator: ", ")
        var sql = "SELECT \(projection) FROM \(source?.from ?? qualifiedName(of: object))"
        let conditions = [source?.condition, scope.sanitizedFilter.isEmpty ? nil : scope.sanitizedFilter].compactMap { $0 }
        if conditions.count > 1 {
            sql += " WHERE " + conditions.map { "(\($0))" }.joined(separator: " AND ")
        } else if let condition = conditions.first {
            sql += " WHERE \(condition)"
        }
        if let limit = scope.rowLimit {
            sql = SQLBuilder.leadingRows(
                sql, limit: max(0, limit), type: databaseType, oracleRelease: SQLBuilder.oracleRelease(of: driver)
            )
        }
        return sql
    }

    // The container the catalog named the object in: its schema, or the database on an engine with no schema layer.
    func qualifiedName(of object: PluginExportTable) -> String {
        let name = catalog.quoteIdentifier(object.name)
        guard let container = self.container(of: object) else { return name }
        return "\(catalog.quoteIdentifier(container)).\(name)"
    }

    private func container(of object: PluginExportTable) -> String? {
        [object.schema, object.databaseName].compactMap { $0 }.first { !$0.isEmpty }
    }

    // A statement that counts what `rowsQuery` reads, or nil where only the catalog can say.
    func rowCountQuery(for object: PluginExportTable) -> String? {
        guard databaseType.speaksSQL else { return nil }
        let scope = object.rowScope
        guard scope.isUnrestricted ? catalog.rowsQuery(for: object) == nil : scope.rowLimit == nil else { return nil }
        var sql = "SELECT COUNT(*) FROM \(qualifiedName(of: object))"
        if !scope.sanitizedFilter.isEmpty {
            sql += " WHERE \(scope.sanitizedFilter)"
        }
        return sql
    }

    func execute(query: String) async throws -> PluginQueryResult {
        try await MobileExportStreams.execute(
            query, on: driver, readOnly: readOnly, skipsTransactionStatements: skipsSnapshotStatements
        )
    }

    // MARK: - Catalog

    func quoteIdentifier(_ identifier: String) -> String {
        catalog.quoteIdentifier(identifier)
    }

    func escapeStringLiteral(_ value: String) -> String {
        catalog.escapeStringLiteral(value)
    }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        try await catalog.fetchTableDDL(table: table, databaseName: databaseName)
    }

    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? {
        try await catalog.fetchApproximateRowCount(table: table, databaseName: databaseName)
    }

    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo] {
        try await catalog.fetchDependentSequences(table: table, databaseName: databaseName)
    }

    func fetchDependentTypes(table: String, databaseName: String) async throws -> [PluginEnumTypeInfo] {
        try await catalog.fetchDependentTypes(table: table, databaseName: databaseName)
    }

    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
        let columns = try await catalog.fetchColumns(table: table, databaseName: databaseName)
        rememberTablesReadByStar([table: columns], databaseName: databaseName)
        return columns
    }

    func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] {
        let columns = try await catalog.fetchAllColumns(databaseName: databaseName)
        rememberTablesReadByStar(columns, databaseName: databaseName)
        return columns
    }

    func fetchForeignKeys(table: String, databaseName: String) async throws -> [PluginForeignKeyInfo] {
        try await catalog.fetchForeignKeys(table: table, databaseName: databaseName)
    }

    func fetchAllForeignKeys(databaseName: String) async throws -> [String: [PluginForeignKeyInfo]] {
        try await catalog.fetchAllForeignKeys(databaseName: databaseName)
    }

    var tableDDLIncludesForeignKeys: Bool {
        catalog.tableDDLIncludesForeignKeys
    }

    func fetchIndexDDL(table: String, databaseName: String) async throws -> [String] {
        try await catalog.fetchIndexDDL(table: table, databaseName: databaseName)
    }

    func fetchForeignKeyDDL(table: String, databaseName: String) async throws -> [String]? {
        try await catalog.fetchForeignKeyDDL(table: table, databaseName: databaseName)
    }

    func fetchCommentDDL(table: String, databaseName: String) async throws -> [String] {
        try await catalog.fetchCommentDDL(table: table, databaseName: databaseName)
    }

    func fetchObjectDDL(_ object: PluginExportTable) async throws -> String {
        try await catalog.fetchObjectDDL(object)
    }

    func fetchSequence(_ object: PluginExportTable) async throws -> PluginSequenceInfo? {
        try await catalog.fetchSequence(object)
    }

    func scriptText(for ddl: String) -> String {
        catalog.scriptText(for: ddl)
    }

    var lexicalFeatures: SQLLexicalFeatures {
        catalog.lexicalFeatures
    }

    func fetchGrantStatements(principal: String, host: String?) async throws -> [String] {
        try await catalog.fetchGrantStatements(principal: principal, host: host)
    }

    var supportsCascadeDrop: Bool {
        catalog.supportsCascadeDrop
    }

    // No guess without the routine's kind: PostgreSQL refuses `DROP FUNCTION` on a procedure.
    func dropStatement(for object: PluginExportTable) -> String? {
        if object.kind == .routine, PluginRoutineKind(rawValue: object.tableType.lowercased()) == nil {
            return nil
        }
        return catalog.dropStatement(for: object)
    }

    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? {
        try await catalog.openSessionScope(for: purpose)
    }

    func closeSessionScope(_ scope: PluginSessionScope) async throws {
        try await catalog.closeSessionScope(scope)
    }

    func fetchCreationScope(_ object: PluginExportTable) async throws -> PluginStatementScope? {
        try await catalog.fetchCreationScope(object)
    }

    func fetchIndexes(table: String, databaseName: String) async throws -> [PluginIndexInfo] {
        try await catalog.fetchIndexes(table: table, databaseName: databaseName)
    }

    func fetchObjectComment(_ object: PluginExportTable) async throws -> String? {
        try await catalog.fetchObjectComment(object)
    }
}
