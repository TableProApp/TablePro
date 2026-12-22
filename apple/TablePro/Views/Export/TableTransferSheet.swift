//
//  TableTransferSheet.swift
//  TablePro
//

import AppKit
import os
import SwiftUI
import TableProPluginKit

// Copy To for an engine the object copy cannot read: rows only, into tables that exist, since creating them means
// translating one engine's DDL into another's.
struct TableTransferSheet: View {
    @ObservedObject private var databaseManager = DatabaseManager.shared
    private static let logger = Logger(subsystem: "com.TablePro", category: "TableTransferSheet")

    @Binding var isPresented: Bool
    let sourceConnection: DatabaseConnection
    let launch: TableTransferLaunch
    var sheetWork: SheetWorkScope?

    @StateObject private var service = TableTransferService()
    @State private var destinationConnectionId: UUID?
    @State private var destinationDatabase = ""
    @State private var availableDestinations: [DatabaseConnection] = []
    @State private var destinationDatabases: [String] = []
    @State private var destinationSchemas: [String] = []
    @State private var destinationSchema = ""
    // Loads of the destination's databases and schemas still running: until they end, the scope is not known.
    @State private var resolvingDestination = 0
    @State private var destinationFailure: String?
    @State private var sourceTables: [ExportObjectItem] = []
    @State private var deleteExistingRows = false
    @State private var wrapInTransaction = true
    @State private var isLoading = true
    @State private var phase: Phase = .form
    @State private var errorMessage: String?
    @State private var hostWindow: NSWindow?

    private enum Phase {
        case form
        case running
        case finished(TransferResult)
    }

    // Read before anything is written, so the sheet can show what will map.
    // Per table by its bytes: two tables whose names String equates are two tables to the server.
    @State private var sourceColumns: [CatalogName: [String]] = [:]
    @State private var destinationColumns: [CatalogName: [String]] = [:]
    // Source column to destination column, per table the user paired by hand. Absent means the name match.
    @State private var mappings: [CatalogName: [String: String]] = [:]
    @State private var inspectedTable: CatalogName?
    @State private var isMatching = false

    private var destinationConnection: DatabaseConnection? {
        guard let destinationConnectionId else { return nil }
        return availableDestinations.first { $0.id == destinationConnectionId }
    }

    private var selectedTables: [ExportObjectItem] {
        sourceTables.filter(\.isSelected)
    }

    private var isRunning: Bool {
        if case .running = phase { return true }
        return false
    }

    private var canTransfer: Bool {
        !isRunning && !selectedTables.isEmpty && destinationScope != nil && destinationFailure == nil
    }

    private var stage: TransferStage {
        switch phase {
        case .form: return .form
        case .running: return .running
        case .finished: return .finished
        }
    }

    var body: some View {
        TransferScaffold(
            String(localized: "Copy To"),
            lead: String(localized: "Rows are copied into tables that already exist on the destination."),
            stage: stage
        ) {
            formContent
                .frame(minWidth: 480, idealWidth: 520, minHeight: 380, idealHeight: 440)
        } status: {
            if let message = errorMessage ?? destinationFailure {
                TransferStatusText(message, severity: .error)
            } else if selectedTables.isEmpty, !isLoading {
                TransferStatusText(String(localized: "Choose at least one table to copy."))
            } else if destinationConnection == nil, !isLoading {
                TransferStatusText(String(localized: "Choose where to copy to."))
            }
        } actions: {
            Button(String(localized: "Cancel")) { isPresented = false }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Copy")) { Task { await runTransfer() } }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .disabled(!canTransfer)
        } running: {
            TransferProgressSheet(progress: transferProgress, onStop: { service.cancel() })
        } finished: {
            if case .finished(let result) = phase {
                TransferResultView(
                    result,
                    onBack: result.returnsToForm ? { phase = .form } : nil,
                    onDone: { isPresented = false }
                )
            }
        }
        .background {
            WindowAccessor { window in hostWindow = window }
        }
        .task { await load() }
        // Stop owns Escape while the transfer runs.
        .onExitCommand {
            guard !isRunning else { return }
            isPresented = false
        }
    }

    @ViewBuilder
    private var formContent: some View {
        if isLoading {
            ProgressView()
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Form {
                destinationSection
                Section(String(localized: "Tables")) {
                    ForEach(sourceTables) { table in
                        HStack(spacing: 6) {
                            Toggle(table.name, isOn: binding(for: table))
                                .toggleStyle(.checkbox)
                            Spacer(minLength: 4)
                            if table.isSelected {
                                mappingSummary(for: table.name)
                            }
                        }
                    }
                }
                Section {
                    Toggle(String(localized: "Delete existing rows first"), isOn: $deleteExistingRows)
                    Toggle(String(localized: "Wrap each table in a transaction"), isOn: $wrapInTransaction)
                }
            }
            .formStyle(.grouped)
            .disabled(isRunning)
        }
    }

    private var destinationSection: some View {
        Section(String(localized: "Destination")) {
            Picker(String(localized: "Connection"), selection: $destinationConnectionId) {
                Text("Choose a connection").tag(UUID?.none)
                ForEach(availableDestinations) { connection in
                    Text(connection.name).tag(UUID?.some(connection.id))
                }
            }
            .onChange(of: destinationConnectionId) { _ in
                resolvingDestination += 1
                Task {
                    defer { resolvingDestination -= 1 }
                    await resolveDestination()
                }
            }

            if !destinationDatabases.isEmpty {
                Picker(String(localized: "Database"), selection: Binding(
                    get: { destinationDatabase },
                    set: { database in
                        destinationDatabase = database
                        resolvingDestination += 1
                        Task {
                            defer { resolvingDestination -= 1 }
                            await loadDestinationSchemas()
                            await reloadDestinationColumns()
                        }
                    }
                )) {
                    ForEach(destinationDatabases, id: \.self) { database in
                        Text(database).tag(database)
                    }
                }
            }

            if !destinationSchemas.isEmpty {
                Picker(String(localized: "Schema"), selection: Binding(
                    get: { destinationSchema },
                    set: { schema in
                        destinationSchema = schema
                        Task { await reloadDestinationColumns() }
                    }
                )) {
                    ForEach(destinationSchemas, id: \.self) { schema in
                        Text(schema).tag(schema)
                    }
                }
            }
        }
    }

    private var transferProgress: TransferProgress {
        let state = service.state
        return TransferProgress(
            job: .tableTransfer(wrapsEachTable: wrapInTransaction),
            item: state.currentTable,
            step: TransferProgress.Step(index: state.currentTableIndex, count: state.totalTables),
            completed: Int64(state.transferredRows),
            unit: .rows
        )
    }

    // A table whose columns match nothing is called out here rather than failing on its first batch.
    @ViewBuilder
    private func mappingSummary(for table: String) -> some View {
        if isMatching, destinationColumns[catalogName: table] == nil {
            ProgressView()
                .controlSize(.mini)
        } else if let columns = destinationColumns[catalogName: table], let destinationScope {
            let mapping = resolvedMapping(for: table)
            if mapping.isEmpty {
                NoticeLabel(String(localized: "No columns match"), severity: .error)
                    .font(.caption)
            } else {
                Text(mappingLabel(mapping, fields: sourceColumns[catalogName: table] ?? []))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Button(String(localized: "Columns…")) { inspectedTable = CatalogName(table) }
                .controlSize(.small)
                .help(String(localized: "Choose which source column writes each destination column"))
                .popover(isPresented: Binding(
                    get: { inspectedTable == CatalogName(table) },
                    set: { if !$0, inspectedTable == CatalogName(table) { inspectedTable = nil } }
                ), arrowEdge: .trailing) {
                    ColumnMappingPopover(
                        title: String(format: String(localized: "Columns for %@"), table),
                        tableName: table,
                        sourceTitle: table,
                        fields: sourceColumns[catalogName: table] ?? [],
                        columns: columns,
                        current: mapping,
                        scope: TableScope(table: table, in: destinationScope),
                        onApply: { chosen in
                            mappings[CatalogName(table)] = chosen
                            inspectedTable = nil
                        },
                        onCancel: { inspectedTable = nil }
                    )
                }
        } else {
            NoticeLabel(String(localized: "No such table"), severity: .error)
                .font(.caption)
        }
    }

    private func mappingLabel(_ mapping: [String: String], fields: [String]) -> String {
        let skipped = fields.filter { mapping[$0] == nil }.count
        guard skipped == 0 else {
            return String(
                format: String(localized: "%1$lld mapped, %2$lld skipped"),
                Int64(mapping.count),
                Int64(skipped))
        }
        return String(format: String(localized: "%lld mapped"), Int64(mapping.count))
    }

    // A pairing made by hand keeps only what both tables still have; without one, the columns pair by name.
    private func resolvedMapping(for table: String) -> [String: String] {
        let fields = sourceColumns[catalogName: table] ?? []
        let columns = destinationColumns[catalogName: table] ?? []
        guard let chosen = mappings[catalogName: table] else {
            return ImportColumnMatcher.nameMapping(fields: fields, columns: columns)
        }
        return chosen.filter { fields.contains($0.key) && columns.contains($0.value) }
    }

    private func binding(for table: ExportObjectItem) -> Binding<Bool> {
        Binding(
            get: { sourceTables.first { $0.id == table.id }?.isSelected ?? false },
            set: { isOn in
                guard let index = sourceTables.firstIndex(where: { $0.id == table.id }) else { return }
                sourceTables[index].isSelected = isOn
                guard isOn else { return }
                Task { await loadColumnsForSelection(on: destinationScope) }
            }
        )
    }

    // MARK: - Loading

    // Only open connections, so the sheet never connects mid-flow; read-only ones are left out rather than refused later.
    @MainActor
    private func load() async {
        availableDestinations = databaseManager.activeSessions.values
            .filter { $0.id != sourceConnection.id && $0.effectiveStatus.isConnected }
            .map { $0.effectiveConnection ?? $0.connection }
            .filter { !$0.safeModeLevel.blocksAllWrites }
            .sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
        if let destination = launch.destination,
           availableDestinations.contains(where: { $0.id == destination.connectionId }) {
            destinationConnectionId = destination.connectionId
        }
        do {
            let scope = sourceScope
            let tables = try await DatabaseManager.shared.withMetadataDriver(
                scope: scope, workload: .bulk
            ) { driver in
                try await driver.fetchTables(schema: scope.schema)
            }
            sourceTables = tables.filter { $0.type != .sequence }.map { table in
                ExportObjectItem(
                    name: table.name,
                    kind: PluginExportObjectKind.from(tableType: table.type.rawValue),
                    isSelected: launch.tables.contains(CatalogName(table.name))
                )
            }
            .filter { $0.kind.carriesRows }
        } catch {
            errorMessage = error.localizedDescription
        }
        // The picker's onChange is not attached yet and never fires for its first value, so a handed-over
        // destination resolves here, before the form shows it.
        if destinationConnectionId != nil {
            resolvingDestination += 1
            await resolveDestination()
            resolvingDestination -= 1
        }
        isLoading = false
    }

    @MainActor
    private func resolveDestination() async {
        await loadDestinationDatabases()
        await loadDestinationSchemas()
        await reloadDestinationColumns()
    }

    @MainActor
    private func loadDestinationDatabases() async {
        destinationDatabases = []
        destinationDatabase = ""
        guard let destinationConnection else { return }
        guard let driver = DatabaseManager.shared.driver(for: destinationConnection.id) else { return }
        let handedOver = launch.destination?.connectionId == destinationConnection.id
            ? launch.destination?.database
            : nil
        do {
            let databases = try await driver.fetchDatabases()
            // A connection picked while this read ran owns the pickers now.
            guard destinationConnectionId == destinationConnection.id else { return }
            destinationDatabases = databases
            destinationDatabase = [handedOver, destinationConnection.database]
                .compactMap { $0 }
                .first { databases.contains($0) }
                ?? (databases.first ?? "")
        } catch {
            Self.logger.warning("Failed to list destination databases: \(error.localizedDescription)")
            // Some drivers list no databases, so this falls back to the connection's own, or the one handed over.
            guard destinationConnectionId == destinationConnection.id else { return }
            destinationDatabase = handedOver ?? ""
        }
    }

    // Without a schema the writes resolved to wherever the destination session was, often another table of that name.
    @MainActor
    private func loadDestinationSchemas() async {
        destinationSchemas = []
        destinationSchema = ""
        destinationFailure = nil
        guard let destinationConnection,
              PluginManager.shared.supportsSchemaSwitching(for: destinationConnection.type) else { return }
        let database = destinationDatabase.isEmpty ? destinationConnection.database : destinationDatabase
        let scope = DatabaseScope(connectionId: destinationConnection.id, database: database, schema: nil)
        do {
            let schemas = try await DatabaseManager.shared.withMetadataDriver(
                scope: scope, workload: .interactive
            ) { driver in
                try await driver.fetchSchemas()
            }
            guard destinationConnectionId == scope.connectionId, destinationDatabaseName == database else { return }
            destinationSchemas = schemas
            let handedOver = launch.destination.flatMap { destination in
                destination.connectionId == scope.connectionId && destination.database == database
                    ? destination.schema
                    : nil
            }
            destinationSchema = handedOver.flatMap { schemas.contains($0) ? $0 : nil } ?? Self.defaultDestinationSchema(
                source: sourceScope.schema,
                current: DatabaseManager.shared.resolvedScope(
                    database: database, schema: nil, for: destinationConnection.id
                )?.schema,
                engineDefault: PluginManager.shared.defaultSchemaName(for: destinationConnection.type),
                available: schemas
            )
        } catch {
            Self.logger.warning("Failed to list destination schemas: \(error.localizedDescription)")
            guard destinationConnectionId == scope.connectionId, destinationDatabaseName == database else { return }
            // With no schema the writes would land in the session's default one, so Copy waits for a schema.
            destinationFailure = String(
                format: String(localized: "Could not list the schemas of %@: %@"),
                destinationConnection.name, error.localizedDescription
            )
        }
    }

    // The source's own schema when the destination has one of that name, then where the destination is browsing.
    nonisolated static func defaultDestinationSchema(
        source: String?,
        current: String?,
        engineDefault: String?,
        available: [String]
    ) -> String {
        for candidate in [source, current, engineDefault] {
            if let candidate, available.contains(candidate) { return candidate }
        }
        return available.first ?? ""
    }

    @MainActor
    private func reloadDestinationColumns() async {
        destinationColumns = [:]
        mappings = [:]
        await loadColumnsForSelection(on: Self.destinationScope(
            connection: destinationConnection,
            database: destinationDatabase,
            schema: destinationSchema,
            isResolving: false
        ))
    }

    private func transferTitle(destination: DatabaseConnection) -> String {
        let template = selectedTables.count == 1
            ? String(localized: "Copy %1$lld table into %2$@?")
            : String(localized: "Copy %1$lld tables into %2$@?")
        return String(format: template, Int64(selectedTables.count), destination.name)
    }

    // Emptying the destination's tables cannot be undone, so it is confirmed here in words that say
    // so. Every other confirmation a transfer needs is the execution gate's, from Safe Mode.
    @MainActor
    private func confirmDeletingExistingRows(destination: DatabaseConnection) async -> Bool {
        await AlertHelper.confirm(
            title: transferTitle(destination: destination),
            message: String(localized: "Every row in each destination table is deleted first. This cannot be undone."),
            confirmButton: String(localized: "Copy"),
            window: hostWindow
        )
    }

    // Reads the columns on both sides for every ticked table, so the sheet can say what will map
    // before anything is written. Only the ticked ones, because a database of four hundred tables
    // would otherwise pay for four hundred column reads to open a sheet.
    @MainActor
    private func loadColumnsForSelection(on destinationScope: DatabaseScope?) async {
        let tables = selectedTables.map(\.name)
        guard !tables.isEmpty, let destinationConnection else { return }
        isMatching = true
        defer { isMatching = false }

        for table in tables where sourceColumns[catalogName: table] == nil {
            sourceColumns[CatalogName(table)] = await columns(of: table, on: sourceScope)
        }
        guard let destinationScope else { return }
        for table in tables where destinationColumns[catalogName: table] == nil {
            let found = await columns(of: table, on: destinationScope)
            // A schema or database picked while this read ran owns the columns now.
            guard Self.destinationScope(
                connection: destinationConnection,
                database: destinationDatabase,
                schema: destinationSchema,
                isResolving: false
            ) == destinationScope else { return }
            destinationColumns[CatalogName(table)] = found.isEmpty ? nil : found
        }
    }

    @MainActor
    private func columns(of table: String, on scope: DatabaseScope) async -> [String] {
        let schema = scope.schema
        do {
            return try await DatabaseManager.shared.withMetadataDriver(
                scope: scope, workload: .interactive
            ) { driver in
                guard let pluginDriver = driver.plugin else { return [] }
                return try await pluginDriver.fetchColumns(table: table, schema: schema).map(\.name)
            }
        } catch {
            Self.logger.warning("Failed to read source columns: \(error.localizedDescription)")
            return []
        }
    }

    // An explicit schema wins over the session's current one in `resolvedScope`, which is what
    // makes the sheet list the rows the user actually right-clicked.
    private var sourceScope: DatabaseScope {
        DatabaseManager.shared.resolvedScope(
            database: sourceConnection.database, schema: launch.schema, for: sourceConnection.id
        ) ?? DatabaseScope(
            connectionId: sourceConnection.id,
            database: sourceConnection.database,
            schema: launch.schema
        )
    }

    private var destinationScope: DatabaseScope? {
        Self.destinationScope(
            connection: destinationConnection,
            database: destinationDatabase,
            schema: destinationSchema,
            isResolving: resolvingDestination > 0
        )
    }

    private var destinationDatabaseName: String? {
        guard let destinationConnection else { return nil }
        return destinationDatabase.isEmpty ? destinationConnection.database : destinationDatabase
    }

    // The database and schema the user picked, not wherever the destination session was last parked. None while they
    // are still loading: a scope taken then named no schema, and the writes went to the session's own.
    nonisolated static func destinationScope(
        connection: DatabaseConnection?,
        database: String,
        schema: String,
        isResolving: Bool
    ) -> DatabaseScope? {
        guard let connection, !isResolving else { return nil }
        return DatabaseScope(
            connectionId: connection.id,
            database: database.isEmpty ? connection.database : database,
            schema: schema.isEmpty ? nil : schema
        )
    }

    // MARK: - Running

    @MainActor
    private func runTransfer() async {
        guard let destinationConnection, let destinationScope else {
            errorMessage = TableTransferError.notConnected(connectionName: "").localizedDescription
            return
        }
        if deleteExistingRows {
            guard await confirmDeletingExistingRows(destination: destinationConnection) else { return }
        }

        errorMessage = nil
        service.prepareForRun()
        phase = .running
        let transferService = service
        let job = SheetJob(
            .tableTransfer,
            subject: destinationConnection.name,
            connectionName: sourceConnection.name,
            connectionIds: [sourceConnection.id, destinationConnection.id],
            scope: sheetWork,
            // Closing the destination's last window disconnects it, so that close has to list the transfer too.
            listedOnlyForItsWindow: false
        ) {
            transferService.cancel()
        }
        // Anything but a success returns to the form, which shows the error inline.
        defer {
            if isRunning {
                phase = .form
            }
            job.end()
        }

        await loadColumnsForSelection(on: destinationScope)
        // The mapping is read from the scope this run writes to, or not at all.
        guard Self.destinationScope(
            connection: destinationConnection,
            database: destinationDatabase,
            schema: destinationSchema,
            isResolving: false
        ) == destinationScope else {
            errorMessage = String(localized: "The destination changed while the copy started. Check it and copy again.")
            return
        }

        var resolved: [CatalogName: [String: String]] = [:]
        var unmapped: [String] = []
        for table in selectedTables.map(\.name) {
            let mapping = resolvedMapping(for: table)
            guard !mapping.isEmpty else {
                unmapped.append(table)
                continue
            }
            resolved[CatalogName(table)] = mapping
            if mappings[catalogName: table] != nil {
                ColumnMapping.remember(
                    fields: sourceColumns[catalogName: table] ?? [],
                    columns: destinationColumns[catalogName: table] ?? [],
                    columnMapping: mapping,
                    in: TableScope(table: table, in: destinationScope)
                )
            }
        }
        guard unmapped.isEmpty else {
            errorMessage = String(
                format: String(localized: "No column matches the destination for: %@"),
                unmapped.joined(separator: ", "))
            return
        }

        let request = TableTransferService.Request(
            objects: selectedTables,
            sourceType: sourceConnection.type,
            destinationType: destinationConnection.type,
            destinationSchema: destinationScope.schema,
            columnMapping: resolved,
            sourceColumns: sourceColumns,
            deleteExistingRows: deleteExistingRows,
            wrapInTransaction: wrapInTransaction
        )

        let startedAt = ContinuousClock.Instant.now
        do {
            try await service.run(
                request: request,
                source: sourceScope,
                destination: destinationScope,
                operationDescription: transferTitle(destination: destinationConnection),
                confirmedByCaller: deleteExistingRows
            )
            reportFinished(
                .succeeded(OperationSummary(rowsAffected: service.state.transferredRows)),
                destination: destinationConnection,
                since: startedAt)
            presentResult(destination: destinationConnection)
        } catch is PluginImportCancellationError {
            errorMessage = nil
            reportFinished(.cancelled, destination: destinationConnection, since: startedAt)
            presentEnded(error: nil)
        } catch ExecutionGateError.cancelledByUser {
            errorMessage = nil
        } catch let refusal as ExecutionGateError {
            errorMessage = refusal.localizedDescription
        } catch {
            errorMessage = error.localizedDescription
            reportFinished(
                .failed(reason: error.localizedDescription),
                destination: destinationConnection,
                since: startedAt)
            presentEnded(error: error.localizedDescription)
        }
    }

    // Only when the copied tables left something to report; otherwise the form shows the error inline.
    @MainActor
    private func presentEnded(error: String?) {
        guard !service.state.warnings.isEmpty else { return }
        phase = .finished(TransferResults.transferEnded(error: error, warnings: service.state.warnings))
    }

    // Counted from the run, since the selection is the form's and could differ from what ran.
    @MainActor
    private func presentResult(destination: DatabaseConnection) {
        phase = .finished(TransferResults.transferSucceeded(
            tableCount: service.state.totalTables,
            rowCount: service.state.transferredRows,
            destinationName: destination.name,
            warnings: service.state.warnings
        ))
    }

    @MainActor
    private func reportFinished(
        _ outcome: OperationOutcome,
        destination: DatabaseConnection,
        since startedAt: ContinuousClock.Instant
    ) {
        OperationCompletionReporter.shared.report(
            OperationCompletion(
                kind: .dataImport,
                owner: .connection(destination.id),
                connectionId: destination.id,
                connectionName: destination.name,
                databaseName: destinationScope?.database,
                elapsed: startedAt.duration(to: .now),
                outcome: outcome
            )
        )
    }
}

// What the row copy starts from: the tables right-clicked in the sidebar, or the ones the object copy handed over.
struct TableTransferLaunch: Hashable, Sendable {
    var tables: Set<CatalogName> = []
    // Without it the sheet listed whichever schema the session was browsing and matched the bare names there.
    var schema: String?
    // The database the object copy read from; nil means the one the window is browsing.
    var sourceDatabase: String?
    var destination: DatabaseScope?
}
