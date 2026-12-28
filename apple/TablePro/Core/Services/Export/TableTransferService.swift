//
//  TableTransferService.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProPluginKit

enum TableTransferError: LocalizedError {
    case notConnected(connectionName: String)
    case noTablesSelected
    case sameConnectionAndContainer
    case targetMissing(table: String)
    case noMatchingColumns(table: String)
    case contestedDestination(table: String, columns: [String])
    case brokenForeignKey(table: String, constraint: String)
    case transferFailed(String)

    var errorDescription: String? {
        switch self {
        case .notConnected(let connectionName):
            return String(format: String(localized: "Not connected to %@"), connectionName)
        case .noTablesSelected:
            return String(localized: "No tables selected to transfer")
        case .sameConnectionAndContainer:
            return String(localized: "The source and the destination are the same database.")
        case .targetMissing(let table):
            return String(format: String(localized: "The destination has no table named %@"), table)
        case .noMatchingColumns(let table):
            return String(
                format: String(localized: "No column of %@ matches a column on the destination table."),
                table)
        case .contestedDestination(let table, let columns):
            return String(
                format: String(localized: "%1$@: more than one source column is mapped to %2$@."),
                table,
                columns.joined(separator: ", "))
        case .brokenForeignKey(let table, let constraint):
            return ForeignKeyRelaxation.brokenKeyMessage(table: table, constraint: constraint)
        case .transferFailed(let message):
            return String(format: String(localized: "Transfer failed: %@"), message)
        }
    }
}

struct TableTransferState {
    var isTransferring = false
    var currentTable = ""
    var currentTableIndex = 0
    var totalTables = 0
    var transferredRows = 0
    var linkedTables = TransferLinkedTables.none
    var errorMessage: String?
    var warnings: [String] = []
}

// An export source feeding an import sink, with no file between. Rows, not structure: the destination table must exist.
@MainActor
final class TableTransferService: ObservableObject {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "TableTransfer")

    // Bounds residency in bytes as well as rows; the sink applies `SQLWriteBatchBudget` again per statement.
    nonisolated static let batchBudget = SQLWriteBatchBudget(maxRows: 500, maxBytes: 64 * 1_048_576)

    @Published var state = TableTransferState()

    // The same stop, in a form a `@Sendable` closure may read. `isCancelled` is main-actor
    // isolated, and the sink splits one hand-off into many statements off that actor, so it needs
    // its own view of the flag rather than a hop per statement.
    private let cancellationFlag = TransferCancellationFlag()

    // The cap and unreadable-text warnings of the rows the destination kept, so a later failure that rolls its own
    // table back still reports the tables before it.
    private var committedTableWarnings: [String] = []

    private var isCancelled: Bool {
        get { cancellationFlag.isCancelled }
        set { cancellationFlag.isCancelled = newValue }
    }

    // Cleared once, before the run's first cancellable step. The sheet reads both sides' columns
    // before `transfer()` is reached, and a Stop pressed during that read has to survive into it.
    func prepareForRun() {
        isCancelled = false
        // A retry that fails before `transfer` resets the state would show the last run's warnings with its error.
        state.warnings = []
    }

    func cancel() {
        isCancelled = true
    }

    struct Request {
        let objects: [ExportObjectItem]
        let sourceType: DatabaseType
        let destinationType: DatabaseType
        let destinationSchema: String?
        // Per table by its bytes: two tables whose names String equates are two tables to the server.
        let columnMapping: [CatalogName: [String: String]]

        // The source columns per table, so a mapping can be matched by name without re-reading the
        // source schema mid-transfer.
        let sourceColumns: [CatalogName: [String]]

        let deleteExistingRows: Bool
        let wrapInTransaction: Bool

        init(
            objects: [ExportObjectItem],
            sourceType: DatabaseType,
            destinationType: DatabaseType,
            destinationSchema: String? = nil,
            columnMapping: [CatalogName: [String: String]] = [:],
            sourceColumns: [CatalogName: [String]] = [:],
            deleteExistingRows: Bool = false,
            wrapInTransaction: Bool = true
        ) {
            self.objects = objects
            self.sourceType = sourceType
            self.destinationType = destinationType
            self.destinationSchema = destinationSchema
            self.columnMapping = columnMapping
            self.sourceColumns = sourceColumns
            self.deleteExistingRows = deleteExistingRows
            self.wrapInTransaction = wrapInTransaction
        }
    }

    // The gate asks before either lease, so an unanswered prompt holds no connection; leases pin both sides to the sheet's databases.
    func run(
        request: Request,
        source: DatabaseScope,
        destination: DatabaseScope,
        operationDescription: String,
        confirmedByCaller: Bool,
        manager: DatabaseManager = .shared,
        gate: ExecutionGate = ExecutionGateProvider.shared
    ) async throws {
        let sourceSession = manager.driver(for: source.connectionId)
        try await ReadOnlyReadGate.authorize(
            ReadOnlyReadGate.rowScopeStatements(request.objects, databaseType: request.sourceType) { name in
                sourceSession?.quoteIdentifier(name) ?? name
            },
            connectionId: source.connectionId,
            databaseType: request.sourceType,
            gate: gate,
            manager: manager,
            runsIn: source
        )

        var capabilities = CallerCapabilities.interactiveUser
        if confirmedByCaller {
            capabilities.insert(.confirmationPreCleared)
        }
        let decision = await gate.authorize(
            OperationRequest(
                connectionId: destination.connectionId,
                databaseType: request.destinationType,
                sql: nil,
                kind: request.deleteExistingRows ? .destructiveQuery : .importData,
                caller: .importPipeline,
                capabilities: capabilities,
                operationDescription: operationDescription
            )
        )
        if let denial = decision.denialError { throw denial }

        let destinationRoute = manager.executionRoute(for: destination)
        try await manager.withMetadataDriver(scope: source, workload: .bulk) { sourceDriver in
            // Tracked, so an unrelated Stop can't abort it part-applied and the health check doesn't ping into it.
            try await manager.withScopedDriver(
                scope: destination,
                route: destinationRoute,
                workload: .bulk,
                cancellation: .protectedWrite
            ) { destinationDriver in
                try await BulkReadTimeout.lifted(on: [sourceDriver]) {
                    try await self.transfer(
                        request: request,
                        sourceDriver: sourceDriver,
                        destinationDriver: destinationDriver,
                        destinationDatabase: destination.database
                    )
                }
            }
        }
    }

    func transfer(
        request: Request,
        sourceDriver: DatabaseDriver,
        destinationDriver: DatabaseDriver,
        destinationDatabase: String? = nil
    ) async throws {
        let rowObjects = request.objects.filter { $0.kind.carriesRows }
        guard !rowObjects.isEmpty else { throw TableTransferError.noTablesSelected }
        try Self.refuseContestedMappings(request.columnMapping, for: rowObjects)

        // The flag is cleared on the way out, never on the way in. A Stop pressed while the sheet
        // was still reading both sides' columns arrives before this line, and clearing it here
        // threw that press away and started the transfer the user had just stopped.
        state = TableTransferState(isTransferring: true, totalTables: rowObjects.count)
        defer {
            state.isTransferring = false
            isCancelled = false
        }

        let source = ExportDataSourceAdapter(
            driver: sourceDriver,
            databaseType: request.sourceType,
            safeModeIsReadOnly: ExecutionGateProvider.runsAtReadOnly(sourceDriver.connection.id),
            countsUnreadableText: false
        )
        let unreadableText = UnreadableTextTally(databaseType: request.sourceType)
        committedTableWarnings = []
        do {
            // The destination can be the user's own editor session, so the scopes close on every exit.
            try await IdentityInsertSession.withSession(on: destinationDriver) { identityInsert in
                let scopes = await openSessionScopes(
                    for: request, objects: rowObjects, sourceDriver: sourceDriver, destinationDriver: destinationDriver)
                do {
                    let order = await ForeignKeyWriteOrder.read(
                        tables: rowObjects.map(\.name), schema: request.destinationSchema,
                        database: destinationDatabase, on: destinationDriver)
                    try await transferEach(
                        rowObjects, in: order, from: source, request: request, destinationDriver: destinationDriver,
                        identityInsert: identityInsert, unreadableText: unreadableText)
                } catch {
                    await scopes?.close()
                    throw error
                }
                await scopes?.close()
            }
        } catch {
            state.warnings.append(contentsOf: committedTableWarnings)
            throw error
        }
        state.warnings.append(contentsOf: source.cappedTableWarnings)
        state.warnings.append(contentsOf: unreadableText.warnings())
    }

    private func openSessionScopes(
        for request: Request,
        objects: [ExportObjectItem],
        sourceDriver: DatabaseDriver,
        destinationDriver: DatabaseDriver
    ) async -> VerbatimTransferScopes? {
        guard VerbatimTransferScopes.isSameEngine(source: request.sourceType, target: request.destinationType),
              !objects.contains(where: { VerbatimTransferScopes.filtersRows($0.rowScope) }) else { return nil }
        return await VerbatimTransferScopes.open(
            reading: SessionScopeHandle(sourceDriver), writing: SessionScopeHandle(destinationDriver))
    }

    // One table of the run, with everything read that its rows need.
    private struct TableWrite {
        let object: ExportObjectItem
        let sink: ImportDataSinkAdapter
        let mapping: [String: String]
        let columnKinds: CrossEngineColumnKinds?
        let valueTypes: [ValueTypeItem]
    }

    // A source column whose values each have a type of their own, and the SELECT item that reads it.
    struct ValueTypeItem {
        let column: String
        let item: String
    }

    private func transferEach(
        _ rowObjects: [ExportObjectItem],
        in order: ForeignKeyWriteOrder,
        from source: ExportDataSourceAdapter,
        request: Request,
        destinationDriver: DatabaseDriver,
        identityInsert: IdentityInsertSession,
        unreadableText: UnreadableTextTally
    ) async throws {
        var tablesBefore = 0
        for unit in order.units(emptyingFirst: request.deleteExistingRows) {
            var writes: [TableWrite] = []
            state.linkedTables = .none
            for member in unit.members {
                try checkCancellation()
                state.currentTable = rowObjects[member].name
                state.currentTableIndex = tablesBefore + 1
                writes.append(try await prepare(
                    rowObjects[member], from: source, request: request, destinationDriver: destinationDriver,
                    identityInsert: identityInsert))
            }
            guard let owner = writes.first?.sink else { continue }
            // A Stop during those reads must land before "Delete existing rows first" empties the target.
            try checkCancellation()
            do {
                try await transferTogether(
                    writes, tablesBefore: tablesBefore, from: source, request: request,
                    keyChecks: unit.needsRelaxedKeys
                        ? Self.keyChecks(for: writes, in: order, request: request, destinationDriver: destinationDriver)
                        : [],
                    destinationDriver: destinationDriver, unreadableText: unreadableText)
            } catch {
                // Only a rollback took these rows back. Unwrapped, joined or on an engine with no transactions,
                // the destination keeps what it wrote.
                if owner.transactionOutcome != .rolledBack {
                    committedTableWarnings = source.cappedTableWarnings + unreadableText.warnings()
                }
                await owner.closeIdentityInsert()
                throw error
            }
            // Before the session setting closes: a failed OFF does not take back the rows already committed.
            committedTableWarnings = source.cappedTableWarnings + unreadableText.warnings()
            try await owner.finishIdentityInsert()
            tablesBefore += writes.count
        }
    }

    private func prepare(
        _ object: ExportObjectItem,
        from source: ExportDataSourceAdapter,
        request: Request,
        destinationDriver: DatabaseDriver,
        identityInsert: IdentityInsertSession
    ) async throws -> TableWrite {
        let mapping = try await resolveMapping(for: object, request: request, destinationDriver: destinationDriver)
        let columnKinds = try await Self.crossEngineColumnKinds(
            for: object, source: source, request: request, destinationDriver: destinationDriver)
        // Left to the row stream, this read would run after the destination's rows are deleted.
        try await source.readColumnsForStar(of: object.name, databaseName: object.databaseName)
        let sink = ImportDataSinkAdapter(
            driver: destinationDriver,
            databaseType: request.destinationType,
            targetTable: object.name,
            targetSchema: request.destinationSchema,
            columnMapping: mapping,
            sourceFields: Set(request.sourceColumns[catalogName: object.name] ?? []),
            identityInsert: identityInsert,
            targetColumns: columnKinds?.targetColumns,
            isCancelled: { [flag = cancellationFlag] in flag.isCancelled }
        )
        let targetTypeNames = try await sink.readTargetColumns()
        return TableWrite(
            object: object, sink: sink, mapping: mapping, columnKinds: columnKinds,
            valueTypes: try await Self.valueTypeItems(
                for: object, from: source, mapping: mapping, targetTypeNames: targetTypeNames, request: request
            )
        )
    }

    // Empty unless the target has such a column to fill, so no other table's columns are read for it.
    static func valueTypeItems(
        for object: ExportObjectItem,
        from source: ExportDataSourceAdapter,
        mapping: [String: String],
        targetTypeNames: [String: String],
        request: Request
    ) async throws -> [ValueTypeItem] {
        guard VerbatimTransferScopes.isSameEngine(source: request.sourceType, target: request.destinationType) else { return [] }
        let registry = PluginMetadataRegistry.shared
        let fields = Set(mapping.filter {
            registry.holdsTypedValues(typeName: targetTypeNames[$0.value], databaseType: request.destinationType)
        }.keys)
        guard !fields.isEmpty else { return [] }
        let read = object.rowScope.columns
        return try await source.fetchColumns(table: object.name, databaseName: object.databaseName)
            .filter { fields.contains($0.name) && (read.isEmpty || read.contains($0.name)) }
            .filter { registry.holdsTypedValues(typeName: $0.typeNameForClassification, databaseType: request.sourceType) }
            .compactMap { column in
                source.valueTypeExpression(for: column).map { ValueTypeItem(column: column.name, item: $0) }
            }
    }

    // Empty when a key cannot be counted, and then the destination's own checks stay on.
    private static func keyChecks(
        for writes: [TableWrite],
        in order: ForeignKeyWriteOrder,
        request: Request,
        destinationDriver: DatabaseDriver
    ) -> [KeyCheck] {
        guard let plugin = destinationDriver.plugin else { return [] }
        var checks: [KeyCheck] = []
        for table in writes.map(\.object.name) {
            guard let found = ObjectCopyPlanner.keyChecks(
                on: table,
                foreignKeys: EditableForeignKeyDefinition.grouping(order.foreignKeys[catalogName: table] ?? []),
                schema: request.destinationSchema, driver: plugin, databaseType: request.destinationType
            ) else { return [] }
            checks += found.map { KeyCheck(table: table, check: $0) }
        }
        return checks
    }

    private struct KeyCheck {
        let table: String
        let check: ObjectCopyKeyCheck
    }

    struct CrossEngineColumnKinds {
        let source: [String: CanonicalTypeKind]
        let target: [String: CanonicalTypeKind]
        let targetColumns: [ColumnInfo]
    }

    // Read from the catalog before the row stream opens, since a read queued behind the stream can wait for the
    // whole table. A failed read stops the transfer rather than write values the target stores wrong.
    static func crossEngineColumnKinds(
        for object: ExportObjectItem,
        source: ExportDataSourceAdapter,
        request: Request,
        destinationDriver: DatabaseDriver
    ) async throws -> CrossEngineColumnKinds? {
        let sourceFamily = SQLTypeFamily.of(request.sourceType)
        let targetFamily = SQLTypeFamily.of(request.destinationType)
        guard sourceFamily != targetFamily else { return nil }
        let sourceColumns = try await source.fetchColumns(table: object.name, databaseName: object.databaseName)
        let sourceKinds = Self.kinds(of: sourceColumns.map { ($0.name, $0.typeNameForClassification, $0.ddlSpelling) },
                                     family: sourceFamily)
        let targetColumns = try await destinationDriver.fetchColumns(table: object.name, schema: request.destinationSchema)
        let targetKinds = Self.kinds(of: targetColumns.map { ($0.name, $0.typeNameForClassification, $0.ddlSpelling) },
                                     family: targetFamily)
        return CrossEngineColumnKinds(source: sourceKinds, target: targetKinds, targetColumns: targetColumns)
    }

    // A column the catalog did not list keeps the header's type.
    static func crossEngineCoercer(
        for header: PluginStreamHeader,
        mapping: [String: String],
        request: Request,
        kinds: CrossEngineColumnKinds?
    ) -> CrossEngineValueCoercer? {
        guard let kinds else { return nil }
        let sourceFamily = SQLTypeFamily.of(request.sourceType)
        let pairs = header.columns.enumerated().map { index, column -> CrossEngineValueCoercer.ColumnPair in
            let sourceKind = kinds.source[column] ?? (index < header.columnTypeNames.count
                ? SQLTypeParser.parse(header.columnTypeNames[index], family: sourceFamily).kind
                : nil)
            let targetKind = mapping[column].flatMap { kinds.target[$0] }
            return .init(source: sourceKind, target: targetKind)
        }
        let coercer = CrossEngineValueCoercer(pairs: pairs, from: sourceFamily, to: SQLTypeFamily.of(request.destinationType))
        return coercer.isNeeded ? coercer : nil
    }

    private static func kinds(
        of columns: [(name: String, type: String, catalogSpelling: String?)],
        family: SQLTypeFamily
    ) -> [String: CanonicalTypeKind] {
        var kinds: [String: CanonicalTypeKind] = [:]
        for column in columns {
            kinds[column.name] = SQLTypeParser.parse(column.type, catalogSpelling: column.catalogSpelling, family: family).kind
        }
        return kinds
    }

    // Checked for every table before the first is written: the INSERT would name the contested
    // column twice, and the server refuses it only after "Delete existing rows first" has already
    // emptied the table, permanently when the table is not wrapped in a transaction.
    nonisolated static func refuseContestedMappings(
        _ mappings: [CatalogName: [String: String]],
        for objects: [ExportObjectItem]
    ) throws {
        for object in objects {
            guard let mapping = mappings[catalogName: object.name] else { continue }
            let contested = contestedDestinations(in: mapping)
            guard contested.isEmpty else {
                throw TableTransferError.contestedDestination(table: object.name, columns: contested)
            }
        }
    }

    // An empty mapping writes nothing, so a missing one is matched by name and a table matching nothing is refused here.
    private func resolveMapping(
        for object: ExportObjectItem,
        request: Request,
        destinationDriver: DatabaseDriver
    ) async throws -> [String: String] {
        if let supplied = request.columnMapping[catalogName: object.name], !supplied.isEmpty {
            return supplied
        }
        guard let pluginDriver = destinationDriver.plugin else {
            throw TableTransferError.targetMissing(table: object.name)
        }
        let destinationColumns: [String]
        do {
            destinationColumns = try await pluginDriver
                .fetchColumns(table: object.name, schema: request.destinationSchema)
                .map(\.name)
        } catch {
            throw TableTransferError.targetMissing(table: object.name)
        }
        guard !destinationColumns.isEmpty else {
            throw TableTransferError.targetMissing(table: object.name)
        }

        let sourceColumns = request.sourceColumns[catalogName: object.name] ?? []
        let mapping = ImportColumnMatcher.nameMapping(fields: sourceColumns, columns: destinationColumns)
        guard !mapping.isEmpty else {
            throw TableTransferError.noMatchingColumns(table: object.name)
        }
        let unmatched = sourceColumns.filter { mapping[$0] == nil }
        if !unmatched.isEmpty {
            state.warnings.append(String(
                format: String(localized: "%1$@: %2$@ had no column of that name on the destination."),
                object.name,
                unmatched.joined(separator: ", ")))
        }
        return mapping
    }

    // The INSERT would name each of these twice, which every engine refuses.
    nonisolated static func contestedDestinations(in mapping: [String: String]) -> [String] {
        var sourceCount: [String: Int] = [:]
        for target in mapping.values {
            sourceCount[target, default: 0] += 1
        }
        return sourceCount.filter { $0.value > 1 }.keys.sorted()
    }

    // One table, or the tables no order of single transactions suits: emptied children first, filled parents first.
    private func transferTogether(
        _ writes: [TableWrite],
        tablesBefore: Int,
        from source: ExportDataSourceAdapter,
        request: Request,
        keyChecks: [KeyCheck],
        destinationDriver: DatabaseDriver,
        unreadableText: UnreadableTextTally
    ) async throws {
        guard let owner = writes.first?.sink else { return }
        if request.wrapInTransaction {
            do {
                try await owner.beginTransaction()
            } catch is CancellationError {
                // A Stop during BEGIN, which the owner rolled back: the sheet reports it as a stop.
                throw PluginImportCancellationError()
            }
        }
        // Only the transaction this run opened takes the tables back, and the checkbox alone does not open one.
        if writes.count > 1 {
            state.linkedTables = owner.holdsOwnTransaction ? .takenBackTogether
                : request.deleteExistingRows ? .emptiedFirst : .none
        }
        let written = TransferRowCount()
        let startingCount = state.transferredRows
        let progressTask = Task { @MainActor [weak self] in
            // The stream keeps only the newest count, so after each pause the sheet gets the latest one. A count that
            // arrives after the final one is set is older than it, so it never moves the count back.
            for await count in written.updates {
                guard let self else { return }
                self.state.transferredRows = max(self.state.transferredRows, startingCount + count)
                do { try await Task.sleep(for: TransferRowCount.interval) } catch { return }
            }
        }
        defer {
            written.finish()
            progressTask.cancel()
            state.transferredRows = startingCount + written.total
        }
        var emptyTables: [String] = []
        do {
            // A Stop during BEGIN, which is shielded, lands before the delete.
            try checkCancellation()
            if request.deleteExistingRows {
                for write in writes.reversed() {
                    state.currentTable = write.object.name
                    try await write.sink.deleteAllRowsFromTargetTable()
                    // The delete is the destructive half. A Stop arriving while it ran, or while an
                    // empty source stream was awaiting, used to reach the commit without another loop
                    // iteration and make the deletion permanent.
                    try checkCancellation()
                }
            }
            // After the deletes: a table outside the run that points at an emptied one keeps its own ON DELETE rule.
            try await relaxingKeys(
                // Only a rollback can take back rows that turn out to break a key.
                owner.holdsOwnTransaction ? keyChecks : [], on: destinationDriver
            ) {
                for (offset, write) in writes.enumerated() {
                    state.currentTable = write.object.name
                    state.currentTableIndex = tablesBefore + offset + 1
                    try checkCancellation()
                    let wroteAnything = try await Self.copyRows(
                        of: Self.exportTable(for: write.object, from: source, adding: write.valueTypes.map(\.item)),
                        valueTypeColumns: write.valueTypes.map(\.column), from: source, into: write.sink,
                        coercerFor: { @MainActor header in
                            Self.crossEngineCoercer(
                                for: header, mapping: write.mapping, request: request, kinds: write.columnKinds)
                        },
                        cancellation: cancellationFlag, written: written, unreadableText: unreadableText
                    )
                    if !wroteAnything { emptyTables.append(write.object.name) }
                    // The throttle can hold back the last batches, and the commit below can take a while.
                    state.transferredRows = startingCount + written.total
                }
            }
            // The last awaited write is not followed by a loop check, so without this a Stop during
            // it committed anyway and reported success.
            try checkCancellation()
            if request.wrapInTransaction {
                try await owner.commitTransaction()
            }
        } catch {
            if request.wrapInTransaction {
                do {
                    try await owner.rollbackTransaction()
                } catch let rollbackError {
                    // The transaction outlived the Stop or the failure on a connection the app cannot close.
                    Self.logger.warning("Rollback after a failed transfer also failed: \(rollbackError.publicLogShape, privacy: .public)")
                    state.errorMessage = rollbackError.localizedDescription
                    throw TableTransferError.transferFailed(rollbackError.localizedDescription)
                }
            }
            if let outcome = error as? WriteTransactionOutcomeError {
                state.errorMessage = outcome.localizedDescription
                throw TableTransferError.transferFailed(outcome.localizedDescription)
            }
            // A Stop stays a stop, so the sheet reports it as cancelled rather than as a failure.
            if isCancelled || error is PluginImportCancellationError || error is CancellationError {
                throw PluginImportCancellationError()
            }
            state.errorMessage = error.localizedDescription
            throw TableTransferError.transferFailed(error.localizedDescription)
        }

        state.warnings.append(contentsOf: emptyTables.map {
            String(format: String(localized: "%@ had no rows to transfer."), $0)
        })
    }

    private static func exportTable(
        for object: ExportObjectItem, from source: ExportDataSourceAdapter, adding items: [String]
    ) -> PluginExportTable {
        var table = PluginExportTable(
            name: object.name,
            databaseName: object.databaseName,
            tableType: object.kind.rawValue,
            optionValues: object.optionValues,
            schema: source.exportSchema(for: object.databaseName),
            kind: object.kind,
            identity: object.identity,
            parentTable: object.parentTable,
            rowScope: object.rowScope
        )
        table.addedSelectItems = items
        return table
    }

    // The destination's checks go off only for a driver that can turn them off, while every key can be counted and
    // holds already: rows that broke one before this run would read as this run's. What replaces the checks is the
    // same count again before the commit, since turning them back on checks nothing already written.
    private func relaxingKeys(
        _ keyChecks: [KeyCheck],
        on driver: DatabaseDriver,
        _ fill: () async throws -> Void
    ) async throws {
        guard !keyChecks.isEmpty, let plugin = driver.plugin else { return try await fill() }
        let holds = try await ForeignKeyRelaxation.run(on: plugin, when: true) { relaxed in
            guard relaxed else { return false }
            return await keysHold(keyChecks, on: plugin)
        }
        try await ForeignKeyRelaxation.run(on: plugin, when: holds) { relaxed in
            try await fill()
            guard relaxed else { return }
            // Counting a table this run filled can outlast the query timeout, which would take every row back.
            try await BulkReadTimeout.lifted(on: [driver]) {
                for key in keyChecks {
                    try checkCancellation()
                    guard try await ForeignKeyRelaxation.brokenRows(key.check, on: plugin) == 0 else {
                        throw TableTransferError.brokenForeignKey(table: key.table, constraint: key.check.constraint)
                    }
                }
            }
        }
    }

    private func keysHold(_ keyChecks: [KeyCheck], on plugin: any PluginDatabaseDriver) async -> Bool {
        for key in keyChecks {
            do {
                guard !isCancelled, try await ForeignKeyRelaxation.brokenRows(key.check, on: plugin) == 0 else { return false }
            } catch {
                Self.logger.warning("Transferring with foreign key checks on: \(error.publicLogShape, privacy: .public)")
                return false
            }
        }
        return true
    }

    // Off the main actor: building each row's dictionary, coercing it, mapping it and writing the INSERT text took main
    // actor time for every row, in every window. Only the count goes back, through `written`, on a throttle.
    @concurrent
    nonisolated private static func copyRows(
        of exportTable: PluginExportTable,
        valueTypeColumns: [String],
        from source: ExportDataSourceAdapter,
        into sink: ImportDataSinkAdapter,
        coercerFor: @escaping @MainActor @Sendable (PluginStreamHeader) -> CrossEngineValueCoercer?,
        cancellation: TransferCancellationFlag,
        written: TransferRowCount,
        unreadableText: UnreadableTextTally
    ) async throws -> Bool {
        let table = UnreadableTextTally.tableName(of: exportTable)
        // Only the values the mapping writes: a column it leaves out never reaches the destination.
        func insert(_ batch: [KeyedRow]) async throws {
            try await sink.insertRows(
                batch.map(\.values), valueTypes: valueTypeColumns.isEmpty ? [] : batch.map(\.valueTypes)
            )
            unreadableText.record(batch.lazy.map { sink.mappedColumnsAndValues($0.values).1 }, table: table)
            written.add(batch.count)
        }

        var columns: [String] = []
        var coercer: CrossEngineValueCoercer?
        var filler = SQLWriteBatchFiller<KeyedRow>(budget: batchBudget)
        var wroteAnything = false
        for try await element in source.streamRows(for: exportTable) {
            if cancellation.isCancelled { throw PluginImportCancellationError() }
            switch element {
            case .header(let header):
                columns = header.columns.dropLast(valueTypeColumns.count)
                coercer = await coercerFor(header)
            case .rows(let rows):
                for row in rows {
                    let keyed = dictionary(columns: columns, row: coercer?.coerce(row) ?? row)
                    let bytes = batchBudget.byteCount(of: keyed.values)
                    let types = valueTypes(of: row, after: columns.count, columns: valueTypeColumns)
                    guard let batch = filler.append(KeyedRow(values: keyed, valueTypes: types), bytes: bytes) else { continue }
                    try await insert(batch)
                    wroteAnything = true
                }
            }
        }
        if let batch = filler.take() {
            try await insert(batch)
            wroteAnything = true
        }
        return wroteAnything
    }

    nonisolated private struct KeyedRow {
        let values: [String: PluginCellValue]
        let valueTypes: [String: String]
    }

    nonisolated private static func valueTypes(
        of row: [PluginCellValue], after count: Int, columns: [String]
    ) -> [String: String] {
        guard row.count == count + columns.count else { return [:] }
        // As `dictionary(columns:row:)` keeps the last of two columns whose names Swift reads as one.
        return Dictionary(zip(columns, row.suffix(columns.count)).compactMap { column, type in
            type.asText.map { (column, $0) }
        }, uniquingKeysWith: { $1 })
    }

    // A row arrives as positional values and the sink writes by column name, so the two are
    // zipped here. A row shorter than its header is padded with nulls rather than dropped: a
    // driver that omits trailing nulls would otherwise lose whole rows silently.
    nonisolated static func dictionary(columns: [String], row: [PluginCellValue]) -> [String: PluginCellValue] {
        var values: [String: PluginCellValue] = [:]
        values.reserveCapacity(columns.count)
        for (index, column) in columns.enumerated() {
            values[column] = index < row.count ? row[index] : .null
        }
        return values
    }

    private func checkCancellation() throws {
        guard isCancelled else { return }
        throw PluginImportCancellationError()
    }
}

// The rows a transfer wrote, counted off the main actor. Every batch yields its count, the stream keeps only the
// newest, and the sheet takes one at most every `interval`; the final total is read once the copy ends.
internal final class TransferRowCount: @unchecked Sendable {
    internal static let interval = Duration.milliseconds(100)

    private let lock = NSLock()
    private var count = 0
    private let continuation: AsyncStream<Int>.Continuation
    internal let updates: AsyncStream<Int>

    internal init() {
        (updates, continuation) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(1))
    }

    internal var total: Int {
        lock.withLock { count }
    }

    internal func add(_ rows: Int) {
        lock.withLock {
            count += rows
            continuation.yield(count)
        }
    }

    internal func finish() {
        continuation.finish()
    }
}

// A stop the sink can see from off the main actor. `TableTransferService` is `@MainActor`, and the
// sink now sends several statements per hand-off, so without this a Stop was followed by every
// remaining INSERT of the batch.
internal final class TransferCancellationFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var cancelled = false

    internal var isCancelled: Bool {
        get {
            lock.lock()
            defer { lock.unlock() }
            return cancelled
        }
        set {
            lock.lock()
            cancelled = newValue
            lock.unlock()
        }
    }
}
