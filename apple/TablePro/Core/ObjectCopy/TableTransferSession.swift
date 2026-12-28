//
//  TableTransferSession.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProPluginKit

// What the copy hands the transfer: the tables ticked so far, and where they go.
internal struct TableTransferInput: Equatable {
    internal let seed: [ObjectCopySelection]
    internal let target: DatabaseEndpoint?
}

// Copy To's rows only choice: rows into tables that exist, since creating them means translating one engine's DDL into
// another's. It reads any engine, so it is the only choice where the object copy has no SQL to write.
@MainActor
internal final class TableTransferSession: ObservableObject {
    internal struct Reader: Sendable {
        internal var schemas: @MainActor (DatabaseEndpoint, DatabaseConnection) async throws -> [String]
        internal var tables: @MainActor (DatabaseScope, DatabaseConnection) async throws -> [TableInfo]
        internal var columns: @MainActor (String, DatabaseScope) async throws -> [PluginColumnInfo]
    }

    internal enum Phase {
        case form
        case running
        case finished(TransferResult)
    }

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "TableTransferSession")

    internal let source: DatabaseEndpoint
    internal let sourceConnection: DatabaseConnection
    internal let service = TableTransferService()
    private let reader: Reader

    @Published internal private(set) var phase: Phase = .form
    @Published internal private(set) var errorMessage: String?
    @Published internal private(set) var target: DatabaseEndpoint?

    @Published internal private(set) var tables: [ExportObjectItem] = []
    @Published internal private(set) var isLoadingTables = true
    @Published internal private(set) var tableListError: String?
    // The source's schemas, where it has them and the copy named none. One run reads one of them.
    @Published internal private(set) var sourceSchemas: [String] = []
    @Published internal private(set) var sourceSchema: String?
    @Published internal var searchText = ""

    @Published internal var deletesExistingRows = false
    @Published internal var wrapsEachTable = true

    // Read before anything is written, so the sheet can show what will map.
    // Per table by its bytes: two tables whose names String equates are two tables to the server.
    @Published internal private(set) var sourceColumns: [CatalogName: [String]] = [:]
    @Published internal private(set) var targetColumns: [CatalogName: [String]] = [:]
    // Source column to target column, per table the user paired by hand. Absent means the name match.
    @Published private var mappings: [CatalogName: [String: String]] = [:]
    @Published internal var inspectedTable: CatalogName?
    @Published private var columnReads = 0

    private var seed: [ObjectCopySelection]?
    private var tableReads = 0

    internal init(source: DatabaseEndpoint, sourceConnection: DatabaseConnection, reader: Reader = .live) {
        self.source = source
        self.sourceConnection = sourceConnection
        self.reader = reader
    }

    // MARK: - Derived

    internal var tickedTables: [ExportObjectItem] {
        tables.filter(\.isSelected)
    }

    internal var filteredTables: [ExportObjectItem] {
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return tables }
        return tables.filter { $0.name.localizedCaseInsensitiveContains(query) }
    }

    // Nil while the shown tables mix ticked and unticked, so Select All reads as mixed.
    internal var allShownTicked: Bool? {
        let shown = filteredTables
        guard shown.contains(where: { $0.isSelected }) else { return false }
        return shown.allSatisfy { $0.isSelected } ? true : nil
    }

    internal var selectionSummary: String {
        String(
            format: String(localized: "%1$@ of %2$@ selected"),
            tickedTables.count.formatted(.number.grouping(.automatic)),
            tables.count.formatted(.number.grouping(.automatic))
        )
    }

    internal var canCopy: Bool {
        !isLoadingTables && tableListError == nil && disabledReason == nil
    }

    internal var disabledReason: String? {
        if tickedTables.isEmpty { return String(localized: "Choose at least one table to copy.") }
        guard let target else { return String(localized: "Choose where to copy to.") }
        return targetRefusal(target)
    }

    // The transfer holds a connection on each side while the rows stream, so one connection cannot be both.
    private func targetRefusal(_ target: DatabaseEndpoint) -> String? {
        if let reason = ObjectCopyEligibility.targetRefusal(target) { return reason }
        guard target.connectionId == source.connectionId else { return nil }
        return String(
            format: String(localized: "Rows are copied into another connection. Choose one other than %@."),
            source.connectionName
        )
    }

    private var usableTarget: DatabaseEndpoint? {
        target.flatMap { targetRefusal($0) == nil ? $0 : nil }
    }

    // An explicit schema wins over the session's current one, so the sheet lists the rows the user right-clicked.
    private var sourceScope: DatabaseScope {
        let schema = sourceSchema ?? source.schema
        return DatabaseManager.shared.resolvedScope(
            database: source.database, schema: schema, for: source.connectionId
        ) ?? DatabaseScope(connectionId: source.connectionId, database: source.database, schema: schema)
    }

    // MARK: - Source tables

    internal func adopt(_ input: TableTransferInput) async {
        // Pairs chosen for one target's tables mean nothing for another's.
        if target?.scope != input.target?.scope { clearTargetColumns() }
        target = input.target
        errorMessage = nil
        guard seed != input.seed else {
            await loadColumns()
            return
        }
        seed = input.seed
        sourceSchemas = []
        sourceSchema = nil
        await loadTables()
    }

    // Moves at once, so the pop-up shows the choice while `loadTables` reads it.
    internal func chooseSourceSchema(_ schema: String) {
        sourceSchema = schema
    }

    internal func loadTables() async {
        tableReads += 1
        let read = tableReads
        isLoadingTables = true
        tableListError = nil
        clearTargetColumns()
        sourceColumns = [:]
        do {
            if sourceSchemas.isEmpty, source.schema?.nilIfEmpty == nil,
               PluginManager.shared.supportsSchemaSwitching(for: source.databaseType) {
                let schemas = try await reader.schemas(source, sourceConnection)
                guard read == tableReads else { return }
                sourceSchemas = schemas
                sourceSchema = Self.defaultSchema(
                    ticked: seed?.compactMap(\.schema).first,
                    current: sourceScope.schema,
                    engineDefault: PluginManager.shared.defaultSchemaName(for: source.databaseType),
                    available: schemas
                )
            }
            let scope = sourceScope
            let found = try await reader.tables(scope, sourceConnection)
            guard read == tableReads else { return }
            let ticked = tickedNames(in: scope.schema)
            tables = found.filter { $0.type != .sequence }.map { table in
                ExportObjectItem(
                    name: table.name,
                    kind: PluginExportObjectKind.from(tableType: table.type.rawValue),
                    isSelected: ticked.contains(CatalogName(table.name))
                )
            }
            .filter { $0.kind.carriesRows }
        } catch {
            guard read == tableReads else { return }
            tables = []
            tableListError = error.localizedDescription
        }
        isLoadingTables = false
        await loadColumns()
    }

    // The ticked tables' own schema, then where the source is browsing.
    nonisolated internal static func defaultSchema(
        ticked: String?,
        current: String?,
        engineDefault: String?,
        available: [String]
    ) -> String? {
        for candidate in [ticked, current, engineDefault] {
            if let candidate, available.contains(candidate) { return candidate }
        }
        return available.first
    }

    // By bytes: a server keeps apart two spellings of a name String equates.
    private func tickedNames(in schema: String?) -> Set<CatalogName> {
        let named = (seed ?? []).filter { selection in
            guard let own = selection.schema?.nilIfEmpty, let schema = schema?.nilIfEmpty else { return true }
            return CatalogName.same(own, schema)
        }
        return Set(named.map { CatalogName($0.name) })
    }

    // A newly ticked table's columns are read by `loadColumns`.
    internal func setTicked(_ table: ExportObjectItem, _ isTicked: Bool) {
        guard let index = tables.firstIndex(where: { $0.id == table.id }) else { return }
        tables[index].isSelected = isTicked
    }

    // Acts on what the search shows, so a search never unticks a table out of view.
    internal func toggleAllShown() {
        let shown = Set(filteredTables.map(\.id))
        let ticks = allShownTicked != true
        var changed = tables
        for index in changed.indices where shown.contains(changed[index].id) {
            changed[index].isSelected = ticks
        }
        tables = changed
    }

    // MARK: - Columns

    private func clearTargetColumns() {
        targetColumns = [:]
        mappings = [:]
        inspectedTable = nil
    }

    internal enum Match: Equatable {
        case noTarget
        case reading
        case noTable
        case noColumns
        case mapped(count: Int, skipped: Int)
    }

    internal func match(for table: String) -> Match {
        guard usableTarget != nil else { return .noTarget }
        guard targetColumns[catalogName: table] != nil else { return columnReads > 0 ? .reading : .noTable }
        let pairs = mapping(for: table)
        guard !pairs.isEmpty else { return .noColumns }
        let skipped = (sourceColumns[catalogName: table] ?? []).filter { pairs[$0] == nil }.count
        return .mapped(count: pairs.count, skipped: skipped)
    }

    // A pairing made by hand keeps only what both tables still have; without one, the columns pair by name.
    internal func mapping(for table: String) -> [String: String] {
        let fields = sourceColumns[catalogName: table] ?? []
        let columns = targetColumns[catalogName: table] ?? []
        guard let chosen = mappings[catalogName: table] else {
            return ImportColumnMatcher.nameMapping(fields: fields, columns: columns)
        }
        return chosen.filter { fields.contains($0.key) && columns.contains($0.value) }
    }

    internal func setMapping(_ mapping: [String: String], for table: String) {
        mappings[CatalogName(table)] = mapping
        inspectedTable = nil
    }

    // Only the ticked tables: a database of four hundred would otherwise pay for four hundred reads to open a sheet.
    internal func loadColumns() async {
        let names = tickedTables.map(\.name)
        guard !names.isEmpty, let target = usableTarget?.scope else { return }
        columnReads += 1
        defer { columnReads -= 1 }

        let source = sourceScope
        for name in names where sourceColumns[catalogName: name] == nil {
            let found = await columns(of: name, on: source)
            guard source == sourceScope else { return }
            sourceColumns[CatalogName(name)] = found.map(\.name)
        }
        for name in names where targetColumns[catalogName: name] == nil {
            let found = await columns(of: name, on: target)
            // A schema or a target picked while this read ran owns the columns now.
            guard source == sourceScope, usableTarget?.scope == target else { return }
            // No server takes a value for a generated column, so none is offered to write to.
            targetColumns[CatalogName(name)] = found.isEmpty ? nil : found.filter { !$0.isGenerated }.map(\.name)
        }
    }

    private func columns(of table: String, on scope: DatabaseScope) async -> [PluginColumnInfo] {
        do {
            return try await reader.columns(table, scope)
        } catch {
            Self.logger.warning("Failed to read columns: \(error.publicLogShape, privacy: .public)")
            return []
        }
    }

    // MARK: - Running

    internal var copyTitle: String {
        let template = tickedTables.count == 1
            ? String(localized: "Copy %1$lld table into %2$@?")
            : String(localized: "Copy %1$lld tables into %2$@?")
        return String(format: template, Int64(tickedTables.count), target?.connectionName ?? "")
    }

    internal func backToForm() {
        phase = .form
    }

    internal func run(sheetWork: SheetWorkScope?) async {
        guard canCopy, let target = usableTarget else { return }
        errorMessage = nil
        service.prepareForRun()
        phase = .running
        let transferService = service
        let job = SheetJob(
            .tableTransfer,
            subject: target.connectionName,
            connectionName: sourceConnection.name,
            connectionIds: [source.connectionId, target.connectionId],
            scope: sheetWork,
            // Closing the target's last window disconnects it, so that close has to list the transfer too.
            listedOnlyForItsWindow: false
        ) {
            transferService.cancel()
        }
        // Anything but a success returns to the form, which shows the error inline.
        defer {
            if case .running = phase { phase = .form }
            job.end()
        }

        await loadColumns()
        guard let transfer = request(to: target) else { return }
        let startedAt = ContinuousClock.Instant.now
        do {
            try await service.run(
                request: transfer,
                source: sourceScope,
                destination: target.scope,
                operationDescription: copyTitle,
                confirmedByCaller: deletesExistingRows
            )
            report(.succeeded(OperationSummary(rowsAffected: service.state.transferredRows)), to: target, since: startedAt)
            // Counted from the run, since the selection is the form's and could differ from what ran.
            phase = .finished(TransferResults.transferSucceeded(
                tableCount: service.state.totalTables,
                rowCount: service.state.transferredRows,
                destinationName: target.connectionName,
                warnings: service.state.warnings
            ))
        } catch is PluginImportCancellationError {
            report(.cancelled, to: target, since: startedAt)
            presentEnded(error: nil)
        } catch ExecutionGateError.cancelledByUser {
            errorMessage = nil
        } catch let refusal as ExecutionGateError {
            errorMessage = refusal.localizedDescription
        } catch {
            errorMessage = error.localizedDescription
            report(.failed(reason: error.localizedDescription), to: target, since: startedAt)
            presentEnded(error: error.localizedDescription)
        }
    }

    // Nil, with the reason in `errorMessage`, when a table has no column to write.
    internal func request(to target: DatabaseEndpoint) -> TableTransferService.Request? {
        var resolved: [CatalogName: [String: String]] = [:]
        var unmapped: [String] = []
        for table in tickedTables.map(\.name) {
            let pairs = mapping(for: table)
            guard !pairs.isEmpty else {
                unmapped.append(table)
                continue
            }
            resolved[CatalogName(table)] = pairs
            if mappings[catalogName: table] != nil {
                ColumnMapping.remember(
                    fields: sourceColumns[catalogName: table] ?? [],
                    columns: targetColumns[catalogName: table] ?? [],
                    columnMapping: pairs,
                    in: TableScope(table: table, in: target.scope)
                )
            }
        }
        guard unmapped.isEmpty else {
            errorMessage = String(
                format: String(localized: "No column matches the destination for: %@"),
                unmapped.joined(separator: ", ")
            )
            return nil
        }
        return TableTransferService.Request(
            objects: tickedTables,
            sourceType: source.databaseType,
            destinationType: target.databaseType,
            destinationSchema: target.schema,
            columnMapping: resolved,
            sourceColumns: sourceColumns,
            deleteExistingRows: deletesExistingRows,
            wrapInTransaction: wrapsEachTable
        )
    }

    // Only when the copied tables left something to report; otherwise the form shows the error inline.
    private func presentEnded(error: String?) {
        guard !service.state.warnings.isEmpty else { return }
        phase = .finished(TransferResults.transferEnded(error: error, warnings: service.state.warnings))
    }

    private func report(_ outcome: OperationOutcome, to target: DatabaseEndpoint, since startedAt: ContinuousClock.Instant) {
        OperationCompletionReporter.shared.report(
            OperationCompletion(
                kind: .dataImport,
                owner: .connection(target.connectionId),
                connectionId: target.connectionId,
                connectionName: target.connectionName,
                databaseName: target.database,
                elapsed: startedAt.duration(to: .now),
                outcome: outcome
            )
        )
    }
}

internal extension TableTransferSession.Reader {
    static let live = Self(
        schemas: { endpoint, connection in
            try await ObjectCopyCatalog().schemas(in: endpoint, connection: connection)
        },
        tables: { scope, connection in
            try await DatabaseManager.shared.ensureConnected(connection)
            return try await DatabaseManager.shared.withMetadataDriver(scope: scope, workload: .bulk) { driver in
                try await driver.fetchTables(schema: scope.schema)
            }
        },
        columns: { table, scope in
            try await DatabaseManager.shared.withMetadataDriver(scope: scope, workload: .interactive) { driver in
                guard let plugin = driver.plugin else { return [] }
                return try await plugin.fetchColumns(table: table, schema: scope.schema)
            }
        }
    )
}
