//
//  ExportDataSourceAdapter.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

final class ExportDataSourceAdapter: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId: String
    private let driver: DatabaseDriver
    private let dbType: DatabaseType
    private let objectCache = ExportObjectCache()

    private static let logger = Logger(subsystem: "com.TablePro", category: "ExportDataSourceAdapter")

    // The sidebar drop prompt's capability, so a dump carries `CASCADE` exactly where the user is offered one. Read
    // at construction on the main actor, where the registry lives; the export plugin asks from its own thread.
    let supportsCascadeDrop: Bool
    let lexicalFeatures: SQLLexicalFeatures
    private let implicitSchemaName: String?
    private let pagination: PaginationCapability
    private let appliesRowScope: Bool
    private let commentableKinds: Set<PluginExportObjectKind>
    private let cappedTables = OSAllocatedUnfairLock<[(table: String, limit: Int)]>(initialState: [])
    private let unreadableText: UnreadableTextTally
    // The rules a masking layer applies to these rows after they leave here.
    private let maskingPolicy: MaskingPolicy
    // The caller reads the connection's level on the main actor, where the gate reads it.
    private let safeModeIsReadOnly: Bool
    private let namesColumnsForStar: Bool
    // What each table's rows are selected by, from the column reads of this run. Empty where `*` returns every column.
    private let columnNamesForStar = OSAllocatedUnfairLock<[String: [String]]>(initialState: [:])
    // Set from a snapshot's opening statement to its COMMIT while the session holds a transaction or locks of the user's.
    private let leavesSessionTransactionAlone = OSAllocatedUnfairLock(initialState: false)
    private let skippedSnapshot = OSAllocatedUnfairLock(initialState: false)
    private let heldTransaction: @MainActor @Sendable (DatabaseDriver) -> Bool

    init(
        driver: DatabaseDriver,
        databaseType: DatabaseType,
        safeModeIsReadOnly: Bool = false,
        maskingPolicy: MaskingPolicy = .none,
        countsUnreadableText: Bool = true,
        heldTransaction: @escaping @MainActor @Sendable (DatabaseDriver) -> Bool = {
            DatabaseManager.shared.sessionTransactions.holdsTransaction(on: $0)
        }
    ) {
        self.heldTransaction = heldTransaction
        self.safeModeIsReadOnly = safeModeIsReadOnly
        self.maskingPolicy = maskingPolicy
        // A transfer turns it off and counts only the values its column mapping writes.
        self.unreadableText = countsUnreadableText
            ? UnreadableTextTally(databaseType: databaseType)
            : UnreadableTextTally(holdsUnreadableText: nil)
        let snapshot = PluginMetadataRegistry.shared.snapshot(for: databaseType)
        self.supportsCascadeDrop = snapshot?.capabilities.supportsCascadeDrop ?? false
        self.lexicalFeatures = SQLLexicalResolver.executionFeatures(for: databaseType, session: driver.sessionLexicalState)
        self.implicitSchemaName = snapshot?.schema.implicitSchemaName
        self.pagination = PaginationCapability.of(databaseType)
        self.namesColumnsForStar = StarSelectList.canLeaveColumnsOut(databaseType)
        self.appliesRowScope = Self.canApplyRowScope(on: databaseType)
        self.commentableKinds = Self.commentableKinds(of: driver)
        self.driver = driver
        self.dbType = databaseType
        self.databaseTypeId = databaseType.rawValue
    }

    static func canApplyRowScope(on databaseType: DatabaseType) -> Bool {
        PluginMetadataRegistry.shared.snapshot(for: databaseType)?.editor.sqlDialect != nil
    }

    // The same test the Structure tab's comment field uses, so the export never asks for a comment
    // the app could not have shown or written.
    static func commentableKinds(of driver: DatabaseDriver) -> Set<PluginExportObjectKind> {
        let types = DatabaseObjectToolEligibility.Support.commentableTypes(of: driver)
        let kinds: [(PluginExportObjectKind, TableInfo.TableType)] = [
            (.table, .table), (.view, .view), (.materializedView, .materializedView), (.foreignTable, .foreignTable)
        ]
        return Set(kinds.filter { types.contains($0.1) }.map(\.0))
    }

    private var pluginDriver: (any PluginDatabaseDriver)? {
        driver.plugin
    }

    // One line per table whose rows stopped at a ceiling, so a partial copy is never reported as the whole table.
    var cappedTableWarnings: [String] {
        cappedTables.withLock { $0 }.map { StreamRowCutWarning.text(table: $0.table, limit: $0.limit) }
    }

    var snapshotWarnings: [String] {
        guard skippedSnapshot.withLock({ $0 }) else { return [] }
        return [String(localized: """
            The tables weren’t read at one snapshot, because the connection is read-only or has a transaction open. \
            Changes made during the export can be in some tables and not in others.
            """)]
    }

    // One line per table whose rows held text the server sent unreadable, so the U+FFFD in their place is never silent.
    var unreadableTextWarnings: [String] {
        unreadableText.warnings()
    }

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginExportStreamElement.cells(streamExportRows(table: table, databaseName: databaseName))
    }

    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginExportStreamElement.cells(streamExportRows(for: object))
    }

    func streamExportRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        streamExportRows(for: PluginExportTable(
            name: table, databaseName: databaseName, tableType: "table", schema: exportSchema(for: databaseName), kind: .table
        ))
    }

    // The masking layer looks a table up by its bare name, so the masks the count follows are found the same way.
    private func countingUnreadableText(
        in rows: AsyncThrowingStream<PluginExportStreamElement, Error>,
        of object: PluginExportTable
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        unreadableText.counting(
            rows,
            of: object,
            rewriteFor: UnreadableTextTally.masked(by: maskingPolicy, table: object.name)
        )
    }

    private func wholeTableRows(
        table: String,
        databaseName: String,
        adding items: [String]
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        guard let pluginDriver else {
            return AsyncThrowingStream { $0.finish(throwing: PluginExportError.exportFailed("No plugin driver available")) }
        }
        if let customQuery = pluginDriver.defaultExportQuery(table: table, schema: exportSchema(for: databaseName)) {
            // A table export only reads, whatever the statement the driver chose classifies as.
            var context = PluginStatementContext()
            context.readOnly = true
            context.enforcesReadOnly = driver.readOnlyRunContext(safeModeIsReadOnly: safeModeIsReadOnly) != nil
            // The driver's own export query is not the app's capped SELECT, so only a limit it declares applies.
            return reportingCut(
                of: pluginDriver.streamExportRows(query: customQuery, context: context),
                table: table,
                engineCeiling: nil
            )
        }
        let query = leadingRowsQuery(
            columns: (["*"] + items).joined(separator: ", "),
            from: qualifiedTableRef(table: table, databaseName: databaseName),
            where: nil,
            limit: nil,
            driver: pluginDriver
        )
        return streamLeadingRows(query: query, table: table)
    }

    // An engine that caps its rows answers a statement with no LIMIT with a smaller default of its own, so every read
    // states a limit, lowered to the ceiling.
    private func leadingRowsQuery(
        columns: String,
        from source: String,
        where condition: String?,
        limit: Int?,
        driver: any PluginDatabaseDriver,
        windowedColumns: String? = nil
    ) -> String {
        SQLRowLimitClause.select(
            columns: columns,
            from: source,
            where: condition,
            limit: Self.rowLimit(requested: limit, pagination: pagination),
            driver: driver,
            databaseType: dbType,
            windowedColumns: windowedColumns
        )
    }

    static func rowLimit(requested: Int?, pagination: PaginationCapability) -> Int? {
        requested.map(pagination.clampedRowCount) ?? pagination.maximumRows
    }

    // Through the adapter, so the text is validated like every other statement: a row scope carries a typed filter.
    private func streamLeadingRows(
        query: String,
        table: String
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        let rows = driver.streamExportRows(query: query, safeModeIsReadOnly: safeModeIsReadOnly)
        return reportingCut(of: rows, table: table, engineCeiling: pagination.maximumRows)
    }

    private func reportingCut(
        of stream: AsyncThrowingStream<PluginExportStreamElement, Error>,
        table: String,
        engineCeiling: Int?
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        let cappedTables = cappedTables
        return ExportRowCut<PluginExportStreamElement>.reporting(stream, engineCeiling: engineCeiling) { limit in
            cappedTables.withLock { $0.append((table, limit)) }
        }
    }

    func streamExportRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        streamExportRows(for: object, from: nil)
    }

    func streamRows(
        for object: PluginExportTable,
        excludingDescendants descendants: [PluginExportTable]?
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let source = pluginDriver?.rowSource(
            of: qualifiedTableRef(table: object.name, databaseName: object.databaseName),
            excludingDescendants: descendants?.map { qualifiedTableRef(table: $0.name, databaseName: $0.databaseName) }
        )
        guard let source else { return streamRows(for: object) }
        return PluginExportStreamElement.cells(streamExportRows(for: object, from: source))
    }

    private func streamExportRows(
        for object: PluginExportTable,
        from source: PluginRowSource?
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        countingUnreadableText(in: scopedRows(for: object, from: source), of: object)
    }

    private func scopedRows(
        for object: PluginExportTable,
        from source: PluginRowSource?
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        guard namesColumnsForStar, object.rowScope.columns.isEmpty, let pluginDriver else {
            return selectedRows(for: object, from: source, columns: object.rowScope.columns)
        }
        return DeferredExportRows.opening { [self] in
            let names = try await columnsForStar(
                of: object.name, databaseName: object.databaseName, driver: pluginDriver
            )
            return selectedRows(for: object, from: source, columns: names)
        }
    }

    func readColumnsForStar(of table: String, databaseName: String) async throws {
        guard namesColumnsForStar, let pluginDriver else { return }
        _ = try await columnsForStar(of: table, databaseName: databaseName, driver: pluginDriver)
    }

    // A failed read fails the table's export, so no file is written with a column missing.
    private func columnsForStar(
        of table: String,
        databaseName: String,
        driver: any PluginDatabaseDriver
    ) async throws -> [String] {
        let key = Self.columnNamesKey(table: table, databaseName: databaseName)
        if let known = columnNamesForStar.withLock({ $0[key] }) { return known }
        let columns = try await driver.fetchColumns(table: table, schema: exportSchema(for: databaseName))
        return rememberColumnNames(columns, key: key)
    }

    @discardableResult
    private func rememberColumnNames(_ columns: [PluginColumnInfo], key: String) -> [String] {
        let names = StarSelectList.names(over: columns) ?? []
        columnNamesForStar.withLock { $0[key] = names }
        return names
    }

    // The bulk read describes the permanent table where the session has a temporary one of its name, so a table with a
    // column to name is read again alone.
    private func rememberTablesReadByStar(_ columnsByTable: [String: [PluginColumnInfo]], databaseName: String) {
        guard namesColumnsForStar else { return }
        for (table, columns) in columnsByTable where StarSelectList.names(over: columns) == nil {
            rememberColumnNames(columns, key: Self.columnNamesKey(table: table, databaseName: databaseName))
        }
    }

    // By bytes, so two tables whose names Swift's String equates keep lists of their own.
    private static func columnNamesKey(table: String, databaseName: String) -> String {
        "\(CatalogName(databaseName).exactKey):\(CatalogName(table).exactKey)"
    }

    // `source` replaces the table's name after FROM, and with it the driver's own export query. No `columns` selects `*`.
    private func selectedRows(
        for object: PluginExportTable,
        from source: PluginRowSource?,
        columns selected: [String]
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        let scope = object.rowScope
        if scope.isUnrestricted, source == nil, selected.isEmpty {
            return wholeTableRows(table: object.name, databaseName: object.databaseName, adding: object.addedSelectItems)
        }
        guard scope.isUnrestricted || appliesRowScope else {
            let reason = String(
                format: String(localized: "%@ cannot be narrowed to some rows or columns, because this database has no SQL."),
                object.name
            )
            return AsyncThrowingStream { $0.finish(throwing: PluginExportError.exportFailed(reason)) }
        }
        guard let pluginDriver else {
            return AsyncThrowingStream { $0.finish(throwing: PluginExportError.exportFailed("No plugin driver available")) }
        }
        let columns = selected.isEmpty ? ["*"] : selected.map { driver.quoteIdentifier($0) }
        let conditions = [source?.condition, scope.sanitizedFilter.nilIfEmpty].compactMap { $0 }
        let aliased = SQLRowLimitClause.distinctlyNamedList(selected, quote: driver.quoteIdentifier)
        let query = leadingRowsQuery(
            columns: (columns + object.addedSelectItems).joined(separator: ", "),
            from: source?.from ?? qualifiedTableRef(table: object.name, databaseName: object.databaseName),
            where: conditions.count > 1
                ? conditions.map { "(\(SQLRowLimitClause.closedCondition($0)))" }.joined(separator: " AND ")
                : conditions.first,
            limit: scope.rowLimit,
            driver: pluginDriver,
            windowedColumns: aliased.map { ([$0] + object.addedSelectItems).joined(separator: ", ") }
        )
        let rows = streamLeadingRows(query: query, table: object.name)
        return aliased == nil ? rows : ExportHeaderNaming.naming(selected, adding: object.addedSelectItems.count, in: rows)
    }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        let schema = exportSchema(for: databaseName)
        guard let pluginDriver else {
            return try await driver.fetchTableDDL(table: table, schema: schema)
        }
        return try await pluginDriver.fetchTableDDL(table: table, schema: schema)
    }

    // At Read-Only each read runs in a read-only transaction of its own, which an open one refuses, so a format's
    // snapshot (`BEGIN`, `START TRANSACTION`, `COMMIT`) is not opened and the export reads table by table.
    func execute(query: String) async throws -> PluginQueryResult {
        let isTransactionStatement = ExportSnapshotStatements.isTransactionStatement(query)
        guard let context = driver.readOnlyRunContext(safeModeIsReadOnly: safeModeIsReadOnly) else {
            if isTransactionStatement, await belongsToUserTransaction(query) { return skipSnapshotStatement(query) }
            return mapToPluginResult(try await driver.execute(query: query))
        }
        guard !isTransactionStatement else { return skipSnapshotStatement(query) }
        return mapToPluginResult(try await driver.execute(query: query, context: context))
    }

    private func skipSnapshotStatement(_ statement: String) -> PluginQueryResult {
        if ExportSnapshotStatements.opensTransaction(statement) { skippedSnapshot.withLock { $0 = true } }
        return ExportSnapshotStatements.noResult
    }

    // MySQL's START TRANSACTION commits the transaction already open, and the snapshot's COMMIT ends one on any engine.
    private func belongsToUserTransaction(_ statement: String) async -> Bool {
        guard ExportSnapshotStatements.opensTransaction(statement) else {
            return leavesSessionTransactionAlone.withLock { $0 }
        }
        let state = await driver.shieldedSessionTransactionState()
        // A read that timed out says nothing, so what the last statement left on the session decides.
        let leavesAlone = if state == .unknown { await heldTransaction(driver) } else { !state.permitsAppTransaction }
        leavesSessionTransactionAlone.withLock { $0 = leavesAlone }
        return leavesAlone
    }

    func quoteIdentifier(_ identifier: String) -> String {
        driver.quoteIdentifier(identifier)
    }

    func escapeStringLiteral(_ value: String) -> String {
        driver.escapeStringLiteral(value)
    }

    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? {
        let schema = exportSchema(for: databaseName)
        guard let pluginDriver else {
            return try await driver.fetchApproximateRowCount(table: table, schema: schema)
        }
        return try await pluginDriver.fetchApproximateRowCount(table: table, schema: schema)
    }

    // Nil when the driver has no schema-wide read; a table the catalog holds no estimate for is absent.
    func fetchBulkApproximateRowCounts(databaseName: String) async throws -> [String: Int]? {
        guard let pluginDriver, pluginDriver.providesBulkTableMetadataFetch else { return nil }
        let metadata = try await pluginDriver.fetchAllTableMetadata(schema: exportSchema(for: databaseName))
        return metadata.compactMapValues { entry in
            entry.rowCount.map { Int(clamping: $0) }
        }
    }

    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo] {
        let schema = exportSchema(for: databaseName)
        guard let pluginDriver else {
            return try await driver.fetchDependentSequences(forTable: table, schema: schema)
                .map { PluginSequenceInfo(name: $0.name, ddl: $0.ddl) }
        }
        return try await pluginDriver.fetchDependentSequencesForExport(table: table, schema: schema)
    }

    func fetchDependentTypes(table: String, databaseName: String) async throws -> [PluginEnumTypeInfo] {
        let schema = exportSchema(for: databaseName)
        guard let pluginDriver else {
            return try await driver.fetchDependentTypes(forTable: table, schema: schema)
                .map { PluginEnumTypeInfo(name: $0.name, labels: $0.labels) }
        }
        return try await pluginDriver.fetchDependentTypesForExport(table: table, schema: schema)
    }

    func fetchColumns(table: String, databaseName: String) async throws -> [PluginColumnInfo] {
        guard let pluginDriver else { return [] }
        let columns = try await pluginDriver.fetchColumns(table: table, schema: exportSchema(for: databaseName))
        if namesColumnsForStar {
            rememberColumnNames(columns, key: Self.columnNamesKey(table: table, databaseName: databaseName))
        }
        return columns
    }

    func valueTypeExpression(for column: PluginColumnInfo) -> String? {
        driver.valueTypeExpression(forColumn: column.name, typeName: column.typeNameForClassification)
    }

    func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] {
        guard let pluginDriver else { return [:] }
        let columns = try await pluginDriver.fetchAllColumnsForExport(schema: exportSchema(for: databaseName))
        rememberTablesReadByStar(columns, databaseName: databaseName)
        return columns
    }

    func fetchForeignKeys(table: String, databaseName: String) async throws -> [PluginForeignKeyInfo] {
        guard let pluginDriver else { return [] }
        return try await pluginDriver.fetchForeignKeys(table: table, schema: exportSchema(for: databaseName))
    }

    func fetchAllForeignKeys(databaseName: String) async throws -> [String: [PluginForeignKeyInfo]] {
        guard let pluginDriver else { return [:] }
        return try await pluginDriver.fetchAllForeignKeysForExport(schema: exportSchema(for: databaseName))
    }

    var tableDDLIncludesForeignKeys: Bool {
        pluginDriver?.tableDDLIncludesForeignKeys ?? false
    }

    var bulkReads: PluginExportBulkReads {
        pluginDriver?.exportBulkReads ?? []
    }

    func fetchAllIndexes(databaseName: String) async throws -> [String: [PluginIndexInfo]] {
        guard let pluginDriver else { return [:] }
        return try await pluginDriver.fetchAllIndexesForExport(schema: exportSchema(for: databaseName))
    }

    func fetchAllIndexDDL(databaseName: String) async throws -> [String: [String]] {
        guard let pluginDriver else { return [:] }
        return try await pluginDriver.fetchAllIndexDDL(schema: exportSchema(for: databaseName))
    }

    func fetchAllTableDDL(databaseName: String) async throws -> [String: String] {
        guard let pluginDriver else { return [:] }
        return try await pluginDriver.fetchAllTableDDL(schema: exportSchema(for: databaseName))
    }

    func fetchAllTableInheritance(databaseName: String) async throws -> [String: PluginTableInheritance] {
        guard let pluginDriver else { return [:] }
        return try await pluginDriver.fetchAllTableInheritance(schema: exportSchema(for: databaseName))
    }

    func fetchAllCommentDDL(databaseName: String) async throws -> [String: [String]] {
        guard let pluginDriver else { return [:] }
        return try await pluginDriver.fetchAllCommentDDL(schema: exportSchema(for: databaseName))
    }

    func fetchAllDependentSequences(databaseName: String) async throws -> [String: [PluginSequenceInfo]] {
        guard let pluginDriver else { return [:] }
        return try await pluginDriver.fetchAllDependentSequences(schema: exportSchema(for: databaseName))
    }

    func fetchAllDependentTypes(databaseName: String) async throws -> [String: [PluginEnumTypeInfo]] {
        guard let pluginDriver else { return [:] }
        return try await pluginDriver.fetchAllDependentTypes(schema: exportSchema(for: databaseName))
    }

    func fetchIndexDDL(table: String, databaseName: String) async throws -> [String] {
        guard let pluginDriver else { return [] }
        return try await pluginDriver.fetchIndexDDL(table: table, schema: exportSchema(for: databaseName))
    }

    func fetchForeignKeyDDL(table: String, databaseName: String) async throws -> [String]? {
        guard let pluginDriver else { return nil }
        return try await pluginDriver.fetchForeignKeyDDL(table: table, schema: exportSchema(for: databaseName))
    }

    func fetchCommentDDL(table: String, databaseName: String) async throws -> [String] {
        guard let pluginDriver else { return [] }
        return try await pluginDriver.fetchCommentDDL(table: table, schema: exportSchema(for: databaseName))
    }

    func fetchIndexes(table: String, databaseName: String) async throws -> [PluginIndexInfo] {
        guard let pluginDriver else { return [] }
        return try await pluginDriver.fetchIndexes(table: table, schema: exportSchema(for: databaseName))
    }

    // Gated before the read: an engine that stores no comments may still count rows to answer.
    func fetchObjectComment(_ object: PluginExportTable) async throws -> String? {
        guard let pluginDriver, commentableKinds.contains(object.kind) else { return nil }
        let comment = try await pluginDriver.fetchObjectComment(
            table: object.name,
            schema: exportSchema(for: object.databaseName)
        )
        guard let comment, !comment.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return comment
    }

    // MARK: - Object DDL

    // A driver addresses a routine, trigger or type through the info object it handed out, whose identity the export
    // item cannot rebuild, so the list is read once per database and the item matched back onto it.
    func fetchObjectDDL(_ object: PluginExportTable) async throws -> String {
        let schema = exportSchema(for: object.databaseName)
        guard let pluginDriver else {
            return try await driver.fetchTableDDL(table: object.name, schema: schema)
        }
        switch object.kind {
        case .table, .foreignTable:
            return try await pluginDriver.fetchTableDDL(table: object.name, schema: schema)
        case .view:
            return try await pluginDriver.fetchViewDefinitionForExport(view: object.name, schema: schema)
        case .materializedView:
            // No fallback to `fetchTableDDL`: on several engines it answers a materialized view with a `CREATE TABLE`,
            // and the dump restored an empty table where the view had been.
            return try await pluginDriver.fetchViewDefinitionForExport(view: object.name, schema: schema)
        case .routine:
            let routine = try await matchedRoutine(object, schema: schema)
            return try await pluginDriver.fetchRoutineDDLForExport(routine)
        case .trigger:
            let trigger = try await matchedTrigger(object, schema: schema)
            return try await pluginDriver.fetchTriggerDDLForExport(trigger)
        case .event:
            let event = try await matchedEvent(object, schema: schema)
            return try await pluginDriver.fetchEventDDL(event)
        case .sequence:
            return try await matchedSequence(object, schema: schema).ddl
        case .userType:
            guard let type = try await cachedUserTypes(schema: schema, databaseName: object.databaseName)
                .first(where: { CatalogName.same($0.name, object.name) })
            else {
                throw PluginObjectSourceError.unsupported(object.name)
            }
            let resolved = try await pluginDriver.fetchUserDefinedType(type)
            guard let definition = resolved.definition, !definition.isEmpty else {
                throw PluginObjectSourceError.unsupported(object.name)
            }
            return definition
        default:
            throw PluginObjectSourceError.unsupported(object.name)
        }
    }

    func fetchSequence(_ object: PluginExportTable) async throws -> PluginSequenceInfo? {
        guard pluginDriver != nil, object.kind == .sequence else { return nil }
        return try await matchedSequence(object, schema: exportSchema(for: object.databaseName))
    }

    // Matched the way `fetchObjectDDL` matches, so the settings wrap the definition the dump writes.
    func fetchCreationScope(_ object: PluginExportTable) async throws -> PluginStatementScope? {
        guard let pluginDriver else { return nil }
        let schema = exportSchema(for: object.databaseName)
        switch object.kind {
        case .routine:
            let routine = try await matchedRoutine(object, schema: schema)
            return try await pluginDriver.fetchRoutineCreationScope(routine)
        case .trigger:
            let trigger = try await matchedTrigger(object, schema: schema)
            return try await pluginDriver.fetchTriggerCreationScope(trigger)
        case .event:
            let event = try await matchedEvent(object, schema: schema)
            return try await pluginDriver.fetchEventCreationScope(event)
        default:
            return nil
        }
    }

    // The kind is part of the match: MySQL keeps functions and procedures apart, so `f()` can name one of each.
    private func matchedRoutine(_ object: PluginExportTable, schema: String?) async throws -> PluginRoutineInfo {
        let kind = Self.routineKind(of: object)
        guard let routine = try await cachedRoutines(schema: schema, databaseName: object.databaseName)
            .first(where: { candidate in
                CatalogName.same(candidate.name, object.name)
                    && CatalogName.same(candidate.argumentSignature ?? "", object.identity ?? "")
                    && (kind == nil || candidate.kind == kind)
            })
        else {
            throw PluginObjectSourceError.unsupported(object.name)
        }
        return routine
    }

    private func matchedTrigger(_ object: PluginExportTable, schema: String?) async throws -> PluginTriggerInfo {
        guard let trigger = try await cachedTriggers(schema: schema, databaseName: object.databaseName)
            .first(where: {
                CatalogName.same($0.name, object.name) && CatalogName.same($0.table, object.parentTable)
            })
        else {
            throw PluginObjectSourceError.unsupported(object.name)
        }
        return trigger
    }

    private func matchedEvent(_ object: PluginExportTable, schema: String?) async throws -> PluginEventInfo {
        guard let event = try await cachedEvents(schema: schema, databaseName: object.databaseName)
            .first(where: { CatalogName.same($0.name, object.name) })
        else {
            throw PluginObjectSourceError.unsupported(object.name)
        }
        return event
    }

    private func matchedSequence(_ object: PluginExportTable, schema: String?) async throws -> PluginSequenceInfo {
        guard let sequence = try await cachedSequences(schema: schema, databaseName: object.databaseName)
            .first(where: { CatalogName.same($0.name, object.name) })
        else {
            throw PluginObjectSourceError.unsupported(object.name)
        }
        return sequence
    }

    // MARK: - Session Scope

    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? {
        try await driver.openSessionScope(for: purpose)
    }

    func closeSessionScope(_ scope: PluginSessionScope) async throws {
        try await driver.closeSessionScope(scope)
    }

    // Only the driver knows how it spells a grantee and a privilege target. `host` is the MySQL-style host part that
    // separates two principals of one name.
    func fetchGrantStatements(principal: String, host: String?) async throws -> [String] {
        guard let management = pluginDriver as? any PluginPrincipalManagement else { return [] }
        return try await management.fetchGrantStatementsForExport(for: PluginPrincipalRef(name: principal, host: host))
    }

    // The owner Compare & Sync saves its scripts with, so a dump ends an Oracle unit on a `/` line and wraps a MySQL
    // routine in a `DELIMITER` block as a saved sync script does.
    func scriptText(for ddl: String) -> String {
        SQLScriptText(
            databaseType: dbType,
            grammar: SQLLexicalResolver.readings(for: dbType, session: driver.sessionLexicalState).execution
        ).scriptText(forDriverText: ddl)
    }

    func dropStatement(for object: PluginExportTable) -> String? {
        guard let pluginDriver else { return nil }
        let schema = exportSchema(for: object.databaseName)
        switch object.kind {
        case .table, .view, .materializedView:
            return pluginDriver.generateDropRelationSQL(name: object.name, kind: object.kind, schema: schema)
        case .trigger:
            guard let parent = object.parentTable else { return nil }
            return pluginDriver.generateDropTriggerSQL(name: object.name, table: parent, schema: schema)
        case .routine:
            // No guess without the kind: PostgreSQL refuses `DROP FUNCTION` on a procedure.
            guard let kind = Self.routineKind(of: object) else { return nil }
            return pluginDriver.generateDropRoutineSQL(
                name: object.name,
                signature: object.identity,
                schema: schema,
                isFunction: kind == .function
            )
        default:
            return nil
        }
    }

    // A routine's `tableType` is its `PluginRoutineKind` raw value; nil when the caller passed the export kind instead.
    static func routineKind(of object: PluginExportTable) -> PluginRoutineKind? {
        guard object.kind == .routine else { return nil }
        return PluginRoutineKind(rawValue: object.tableType.lowercased())
    }

    private func cachedEvents(schema: String?, databaseName: String) async throws -> [PluginEventInfo] {
        try await objectCache.events(forDatabase: databaseName) { [pluginDriver] in
            try await pluginDriver?.fetchEvents(schema: schema) ?? []
        }
    }

    private func cachedSequences(schema: String?, databaseName: String) async throws -> [PluginSequenceInfo] {
        try await objectCache.sequences(forDatabase: databaseName) { [pluginDriver] in
            try await pluginDriver?.fetchSequences(schema: schema) ?? []
        }
    }

    private func cachedRoutines(schema: String?, databaseName: String) async throws -> [PluginRoutineInfo] {
        try await objectCache.routines(forDatabase: databaseName) { [pluginDriver] in
            try await pluginDriver?.fetchRoutines(schema: schema) ?? []
        }
    }

    private func cachedTriggers(schema: String?, databaseName: String) async throws -> [PluginTriggerInfo] {
        try await objectCache.triggers(forDatabase: databaseName) { [pluginDriver] in
            try await pluginDriver?.fetchAllTriggers(schema: schema) ?? []
        }
    }

    private func cachedUserTypes(schema: String?, databaseName: String) async throws -> [PluginUserDefinedTypeInfo] {
        try await objectCache.userTypes(forDatabase: databaseName) { [pluginDriver] in
            try await pluginDriver?.fetchUserDefinedTypes(schema: schema) ?? []
        }
    }

    // MARK: - Helpers

    // A group's name is the container the driver reads in, which is what `schema:` means to a driver without schemas:
    // withheld, a MySQL dump read its DDL from whichever database the connection was on. An empty name is the engine's
    // implicit schema where it has one, else the driver's own container.
    func exportSchema(for databaseName: String) -> String? {
        guard let pluginDriver else { return nil }
        guard !databaseName.isEmpty else {
            guard pluginDriver.supportsSchemas else { return pluginDriver.currentSchema }
            return implicitSchemaName ?? pluginDriver.currentSchema
        }
        return databaseName
    }

    func pluginDatabaseName(for databaseName: String) -> String {
        SchemaQualifiedName.explicitSchema(databaseName, implicitSchemaName: implicitSchemaName) ?? ""
    }

    private func qualifiedTableRef(table: String, databaseName: String) -> String {
        SchemaQualifiedName.render(
            name: table,
            schema: databaseName,
            implicitSchemaName: implicitSchemaName,
            quote: driver.quoteIdentifier
        )
    }

    private func mapToPluginResult(_ result: QueryResult) -> PluginQueryResult {
        var mapped = PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypes.map { $0.rawType ?? "" },
            rows: result.rows,
            rowsAffected: result.rowsAffected,
            executionTime: result.executionTime
        )
        mapped.exportDocuments = result.exportDocuments
        mapped.absentCells = result.absentCells
        return mapped
    }
}

// A window that aliased a repeated column reads it under the alias, so the header names the columns as chosen. The items
// a format added after them keep their own aliases.
// One consumer reads an export stream, so one call at a time reaches the iterator.
final class ExportHeaderNaming: @unchecked Sendable {
    private var iterator: AsyncThrowingStream<PluginExportStreamElement, Error>.AsyncIterator
    private let names: [String]
    private let addedCount: Int

    private init(_ upstream: AsyncThrowingStream<PluginExportStreamElement, Error>, names: [String], addedCount: Int) {
        self.iterator = upstream.makeAsyncIterator()
        self.names = names
        self.addedCount = addedCount
    }

    static func naming(
        _ names: [String],
        adding addedCount: Int = 0,
        in upstream: AsyncThrowingStream<PluginExportStreamElement, Error>
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        let naming = ExportHeaderNaming(upstream, names: names, addedCount: addedCount)
        return AsyncThrowingStream(unfolding: { try await naming.next() })
    }

    private func next() async throws -> PluginExportStreamElement? {
        guard let element = try await iterator.next() else { return nil }
        guard case .header(let header) = element, header.columns.count == names.count + addedCount else { return element }
        var named = PluginStreamHeader(
            columns: names + header.columns.suffix(addedCount), columnTypeNames: header.columnTypeNames, estimatedRowCount: header.estimatedRowCount
        )
        named.columnOrigins = header.columnOrigins
        named.rowLimit = header.rowLimit
        return .header(named)
    }
}
