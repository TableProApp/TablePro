//
//  CompareRunner.swift
//  TablePro
//
//  Runs a comparison, builds its script and applies it.
//
//  It owns the I/O so the session does not. Every read goes through
//  `CompareMetadataService` / `CompareRowService`, which route through
//  `DatabaseManager.withMetadataDriver(scope:)`; nothing here reaches
//  `DatabaseManager.driver(for:)`, which hands back the connection's live
//  interactive driver without the gate that keeps it on one database.
//

import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

@MainActor
internal struct CompareRunner {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "CompareRunner")

    internal let session: CompareSyncSession
    internal let metadataService = CompareMetadataService()
    internal let rowService = CompareRowService()

    internal init(session: CompareSyncSession) {
        self.session = session
    }

    // MARK: - Entry points

    internal func compare() {
        guard session.canCompare else { return }
        session.cancelRunningWork()
        session.errorMessage = nil
        session.notice = nil

        let claim = session.currentClaim
        let startedAt = ContinuousClock.now
        session.runTask = Task { [session] in
            session.activity = .connecting
            defer { session.activity = .idle }
            do {
                let context = try resolveContext()
                if let refusal = try await capabilityRefusal(context) {
                    guard session.ownsAnswer(claim) else { return }
                    session.errorMessage = refusal
                    report(.compareRun, startedAt: startedAt, outcome: .failed(reason: refusal))
                    return
                }
                session.activity = .comparing
                var structureNotice: CompareNotice?
                switch claim.mode {
                case .structure:
                    structureNotice = try await runStructureCompare(context, claim: claim)
                case .data:
                    try await runDataCompare(context, claim: claim)
                }
                guard session.ownsAnswer(claim) else { return }
                // A data comparison with no table ticked has already said so.
                session.notice = session.notice ?? CompareNotice.joined(session.engineNotice, structureNotice)
                report(.compareRun, startedAt: startedAt, outcome: .succeeded(OperationSummary()))
            } catch is CancellationError {
                report(.compareRun, startedAt: startedAt, outcome: .cancelled)
            } catch {
                guard session.ownsAnswer(claim) else { return }
                session.errorMessage = error.localizedDescription
                report(.compareRun, startedAt: startedAt, outcome: .failed(reason: error.localizedDescription))
            }
        }
    }

    private func report(_ kind: TrackedOperationKind, startedAt: ContinuousClock.Instant, outcome: OperationOutcome) {
        guard let endpoint = session.target ?? session.source,
              let windowId = CompareSyncRunRegistry.shared.windowId(of: session) else { return }
        OperationCompletionReporter.shared.report(OperationCompletion(
            kind: kind,
            owner: .compareWindow(windowId),
            connectionId: endpoint.scope.connectionId,
            connectionName: endpoint.connectionName,
            databaseName: endpoint.databaseLabel.isEmpty ? nil : endpoint.databaseLabel,
            elapsed: startedAt.duration(to: .now),
            outcome: outcome
        ))
    }

    internal func buildScript() {
        guard let task = makeScriptTask() else { return }
        session.runTask = task
    }

    /// Builds the script and waits, for the caller that needs one before it can show anything.
    /// Apply takes this route, so a comparison is one press away from the sheet that reviews it
    /// rather than two.
    internal func buildScriptIfNeeded() async -> Bool {
        guard session.statements.isEmpty else { return true }
        guard let task = makeScriptTask() else { return false }
        /// Read after `makeScriptTask`, because cancelling the previous run advances the revision.
        let claim = session.currentClaim
        session.runTask = task
        await task.value
        return session.owns(claim) && !session.statements.isEmpty
    }

    private func makeScriptTask() -> Task<Void, Never>? {
        guard session.canBuildScript else { return nil }
        session.cancelRunningWork()
        session.errorMessage = nil

        let claim = session.currentClaim
        return Task { [session] in
            session.activity = .buildingScript
            defer { session.activity = .idle }
            do {
                let context = try resolveContext()
                let built: [SyncStatement]
                switch session.mode {
                case .structure:
                    built = try await structureStatements(context)
                case .data:
                    built = try await dataStatements(context)
                }
                try Task.checkCancellation()
                /// A script describes one setup and one set of choices. Committing it after either
                /// moved would arm Apply with statements for a database the window no longer names,
                /// or for an object the user has just excluded.
                guard session.owns(claim) else { return }
                guard !built.isEmpty else {
                    session.errorMessage = String(localized: "Nothing is selected to apply.")
                    return
                }
                session.statements = built
                session.detailPane = .script
            } catch is CancellationError {
            } catch {
                /// The full claim, not the answer alone: a build that failed for a selection the
                /// user has since changed would blame an object they had just excluded.
                guard session.owns(claim) else { return }
                session.reportScriptFailure(error)
            }
        }
    }

    internal func apply() {
        guard session.runRefusalReason == nil, let target = session.target else { return }
        session.cancelRunningWork()
        session.errorMessage = nil

        let runProgress = Progress(totalUnitCount: Int64(session.statements.count))
        session.progress = runProgress
        let setupGeneration = session.setupGeneration
        let nonTransactionalObjects = session.mode == .data
            ? session.nonTransactionalTables(in: session.statements)
            : []

        let startedAt = ContinuousClock.now
        session.runTask = Task { [session] in
            session.activity = .applying
            defer {
                session.activity = .idle
                session.progress = nil
            }

            do {
                // Resolved for its validation: it throws when a connection has gone away.
                _ = try resolveContext()
                let statements = session.statements
                let settings = session.executionSettings
                let mode = session.mode
                let result = try await DatabaseManager.shared.withMetadataDriver(scope: target.scope) { driver in
                    guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                        throw CompareSyncError.unsupportedOperation(
                            String(localized: "The target driver cannot run a sync script.")
                        )
                    }
                    return try await CompareSyncExecutor().apply(
                        statements: statements,
                        mode: mode,
                        settings: settings,
                        target: target,
                        driver: plugin,
                        host: driver,
                        progress: runProgress,
                        nonTransactionalObjects: nonTransactionalObjects
                    )
                }
                // Set from what the target kept: a declined, stopped or rolled-back run must not flip the strip to written.
                let wrote = result.writtenStatementCount > 0 || result.transactionOutcome == .unconfirmed
                // A lost reply may have written, but nothing confirmed it, so the strip names no applied statements.
                session.hasWrittenToTarget = session.hasWrittenToTarget || wrote || result.isUnconfirmed
                // The fence if the setup changed anyway: the result describes the pair it ran against.
                guard session.isCurrent(setupGeneration) else {
                    Self.announceCatalogChange(in: target)
                    return
                }
                session.runResult = result
                if wrote {
                    session.lastAction = .applied(
                        Date(), target: target.qualifiedDescription, statements: result.writtenStatementCount
                    )
                }
                // The Apply sheet closed before the run, so the result is reported on the window.
                session.reportRunResult(result, target: target)
                if let problem = session.errorMessage {
                    report(.compareApply, startedAt: startedAt, outcome: .failed(reason: problem))
                } else if result.cancelled {
                    report(.compareApply, startedAt: startedAt, outcome: .cancelled)
                } else {
                    report(
                        .compareApply,
                        startedAt: startedAt,
                        outcome: .succeeded(OperationSummary(statementCount: result.executedCount))
                    )
                }
                // Even a run that reports nothing written may have changed the target, so it compares again first.
                session.markAppliedAndStale()
                Self.announceCatalogChange(in: target)
            } catch is CancellationError {
                Self.announceCatalogChange(in: target)
                report(.compareApply, startedAt: startedAt, outcome: .cancelled)
            } catch {
                session.errorMessage = error.localizedDescription
                Self.announceCatalogChange(in: target)
                report(.compareApply, startedAt: startedAt, outcome: .failed(reason: error.localizedDescription))
            }
        }
    }

    /// A sync script runs DDL against the target, and one that failed or was stopped part way may
    /// already have changed it, so every way out of a run reports the target's catalog as changed.
    private static func announceCatalogChange(in target: DatabaseEndpoint) {
        CatalogChangeService.post(
            .changed(
                CatalogChange(
                    connectionId: target.scope.connectionId,
                    database: target.scope.database,
                    kinds: .everything
                )
            )
        )
    }

    // MARK: - Context

    internal struct Context {
        internal let source: DatabaseEndpoint
        internal let target: DatabaseEndpoint
        internal let sourceConnection: DatabaseConnection
        internal let targetConnection: DatabaseConnection
    }

    internal func resolveContext() throws -> Context {
        guard let source = session.source, let target = session.target else {
            throw CompareSyncError.unsupportedOperation(String(localized: "Choose a source and a target first."))
        }
        let connections = ConnectionStorage.shared.loadConnections()
        guard let sourceConnection = connections.first(where: { $0.id == source.connectionId }) else {
            throw CompareSyncError.unsupportedOperation(missingConnection(source))
        }
        guard let targetConnection = connections.first(where: { $0.id == target.connectionId }) else {
            throw CompareSyncError.unsupportedOperation(missingConnection(target))
        }
        return Context(
            source: source, target: target,
            sourceConnection: sourceConnection, targetConnection: targetConnection
        )
    }

    private func missingConnection(_ endpoint: DatabaseEndpoint) -> String {
        String(
            format: String(localized: "%@ is no longer a saved connection."),
            endpoint.connectionName
        )
    }

    internal func capabilityRefusal(_ context: Context) async throws -> String? {
        if let refusal = try await metadataService.refusalReason(
            for: context.source, connection: context.sourceConnection, mode: session.mode
        ) {
            return refusal
        }
        return try await metadataService.refusalReason(
            for: context.target, connection: context.targetConnection, mode: session.mode
        )
    }

    // MARK: - Structure

    internal struct StructureComparison {
        internal let report: CompareReport
        internal let sourceSnapshots: [String: TableStructureSnapshot]
        internal let targetSnapshots: [String: TableStructureSnapshot]
        internal var notice: CompareNotice?
    }

    private func runStructureCompare(
        _ context: Context,
        claim: CompareSyncSession.RunClaim
    ) async throws -> CompareNotice? {
        let comparison = try await readAndCompareStructure(context)

        try Task.checkCancellation()
        guard session.ownsAnswer(claim) else { throw CancellationError() }

        /// Committed in one synchronous block. Writing the snapshots before the last await and the
        /// report after it let a reset in between leave one pair's snapshots under another pair's
        /// report, which a later script build then turned into DDL for the wrong target.
        session.sourceSnapshots = comparison.sourceSnapshots
        session.targetSnapshots = comparison.targetSnapshots
        let previous = session.report
        session.report = comparison.report
        session.adoptActions(for: comparison.report, replacing: previous)
        session.invalidateScript()
        session.selectedObjectId = session.visibleResults.first?.id
        session.lastAction = .compared(Date(), differences: comparison.report.differenceCount)
        return comparison.notice
    }

    /// The comparison itself, with nothing published. The script build runs it a second time so the
    /// values it is about to generate from can be checked against the two databases as they stand,
    /// and running the comparison rather than a narrower re-read is what keeps the two answers in
    /// the same vocabulary: a verification that normalized differently would refuse honest scripts
    /// and pass dangerous ones.
    private func readAndCompareStructure(_ context: Context) async throws -> StructureComparison {
        let wantsViews = session.includedKinds.contains(.view)
            || session.includedKinds.contains(.materializedView)

        let (sourceReads, targetReads) = try await metadataService.bothSideTableReads(
            context: context, includeViews: wantsViews, profile: .structure
        )
        try Task.checkCancellation()

        let listedSource = sourceReads.filter { CompareTableKindClassifier.kind(of: $0.table) == .table }
        let listedTarget = targetReads.filter { CompareTableKindClassifier.kind(of: $0.table) == .table }
        async let sourceVisibility = metadataService.catalogVisibility(
            for: context.source, connection: context.sourceConnection, tables: listedSource.map(\.table.name)
        )
        async let targetVisibility = metadataService.catalogVisibility(
            for: context.target, connection: context.targetConnection, tables: listedTarget.map(\.table.name)
        )
        let visibility = try await CompareVisibility(source: sourceVisibility, target: targetVisibility)
        let sourceTables = listedSource.map(visibility.sourceRead)
        let targetTables = listedTarget.map(visibility.targetRead)

        var sourceSnapshots = sourceTables.compactMap {
            $0.sourceSnapshot?.droppingCatalogSpellings(ownSchema: context.source.schema)
        }
        var targetSnapshots = targetTables.compactMap {
            $0.snapshot?.droppingCatalogSpellings(ownSchema: context.target.schema)
        }
        var notice: CompareNotice?
        if (sourceSnapshots + targetSnapshots).contains(where: \.hasDescendingKeys) {
            async let sourceOrder = metadataService.keyOrderStorage(context.source, connection: context.sourceConnection)
            async let targetOrder = metadataService.keyOrderStorage(context.target, connection: context.targetConnection)
            if try await !CompareSyncEngineFamily.comparesKeyOrder(sourceOrder, targetOrder) {
                sourceSnapshots = sourceSnapshots.map { $0.droppingKeyOrder() }
                targetSnapshots = targetSnapshots.map { $0.droppingKeyOrder() }
                notice = CompareNotice(
                    title: String(localized: "Index Order Not Compared"),
                    detail: String(localized: """
                        One of the two servers doesn't store DESC in an index, or isn't known to. Indexes that differ only \
                        in that count as equal, and the script writes them ascending.
                        """)
                )
            }
        }

        let options = session.structureOptions
        let sourceSchema = StructureCompareOptions.listedSchema(
            endpoint: context.source.schema, tableSchemas: sourceTables.map(\.table.schema)
        )
        let targetSchema = StructureCompareOptions.listedSchema(
            endpoint: context.target.schema, tableSchemas: targetTables.map(\.table.schema)
        )
        let tableReport = StructureDiffEngine(options: options).compare(
            source: sourceSnapshots,
            target: targetSnapshots,
            sourceSchema: sourceSchema,
            targetSchema: targetSchema,
            unreadableSource: sourceTables.filter { $0.failure != nil }.map { (name: $0.table.name, schema: $0.table.schema) },
            unreadableTarget: targetTables.filter { $0.failure != nil }.map { (name: $0.table.name, schema: $0.table.schema) }
        )

        let sourceByName = Dictionary(
            sourceSnapshots.map { ($0.qualifiedName, $0) }, uniquingKeysWith: { first, _ in first }
        )
        let targetByName = Dictionary(
            targetSnapshots.map { ($0.qualifiedName, $0) }, uniquingKeysWith: { first, _ in first }
        )
        // A pair across two schemas carries the source's name, so its target is found the way the engine paired it.
        let targetByKey = Dictionary(
            targetSnapshots.map { (options.matchKey(name: $0.name, schema: $0.schema, listedIn: targetSchema), $0) },
            uniquingKeysWith: { first, _ in first }
        )

        var results = tableReport.results.map { result -> CompareObjectResult in
            let target = result.status == .onlyInTarget
                ? targetByName[result.id]
                : targetByKey[options.matchKey(name: result.tableName, schema: result.schema, listedIn: sourceSchema)]
            return CompareObjectResult.from(
                result,
                sourceDefinition: sourceByName[result.id].map(TableDefinitionRenderer.lines) ?? [],
                targetDefinition: target.map(TableDefinitionRenderer.lines) ?? []
            )
        }
        results += unreadableResults(sourceTables, targetTables)
        results += try await sourceDefinedResults(context, sourceReads: sourceReads, targetReads: targetReads)

        return StructureComparison(
            report: CompareReport(results: results.map(visibility.settling)),
            sourceSnapshots: sourceByName,
            targetSnapshots: targetByName,
            notice: notice
        )
    }

    /// A table whose metadata could not be read is listed with its reason rather than aborting the
    /// comparison, which is what `CompareObjectResult.comparisonError` is for. Before this, one
    /// unreadable table threw and the user saw no results at all.
    private func unreadableResults(
        _ sourceTables: [TableStructureRead],
        _ targetTables: [TableStructureRead]
    ) -> [CompareObjectResult] {
        var seen: Set<String> = []
        var results: [CompareObjectResult] = []
        for read in sourceTables + targetTables {
            guard let failure = read.failure else { continue }
            let identity = CompareObjectIdentity(kind: .table, schema: read.table.schema, name: read.table.name)
            guard seen.insert(identity.id).inserted else { continue }
            results.append(CompareObjectResult(
                identity: identity, status: .differs, comparisonError: failure
            ))
        }
        return results
    }

    private func sourceDefinedResults(
        _ context: Context,
        sourceReads: [TableStructureRead],
        targetReads: [TableStructureRead]
    ) async throws -> [CompareObjectResult] {
        var results: [CompareObjectResult] = []
        let includedKinds = session.includedKinds
        let diffEngine = SourceObjectDiffEngine(
            options: session.structureOptions,
            sourceDatabaseType: context.source.databaseType,
            targetDatabaseType: context.target.databaseType,
            targetIndexedKinds: SourceObjectIndexes.carriedKinds(on: context.target.databaseType),
            sourceGrammar: SQLLexicalResolver.executionGrammar(
                for: context.source.databaseType, connectionId: context.source.connectionId
            ),
            targetGrammar: SQLLexicalResolver.executionGrammar(
                for: context.target.databaseType, connectionId: context.target.connectionId
            )
        )

        /// Each pair reads two independent endpoints, so the two sides run together rather than the
        /// second waiting out the first.
        let viewKinds = includedKinds.intersection([.view, .materializedView])
        if !viewKinds.isEmpty {
            let sourceViews = sourceReads.filter { viewKinds.contains(CompareTableKindClassifier.kind(of: $0.table)) }
            let targetViews = targetReads.filter { viewKinds.contains(CompareTableKindClassifier.kind(of: $0.table)) }
            async let sourceDefinitions = metadataService.viewDefinitions(
                for: context.source, connection: context.sourceConnection, views: sourceViews
            )
            async let targetDefinitions = metadataService.viewDefinitions(
                for: context.target, connection: context.targetConnection, views: targetViews
            )
            results += try await Self.compare(sourceDefinitions, targetDefinitions, with: diffEngine, context)
        }

        if includedKinds.contains(.procedure) || includedKinds.contains(.function) {
            async let sourceRoutines = metadataService.routineReads(
                for: context.source, connection: context.sourceConnection, readsCreationScopes: true
            )
            async let targetRoutines = metadataService.routineReads(
                for: context.target, connection: context.targetConnection
            )
            results += try await Self.compare(sourceRoutines, targetRoutines, with: diffEngine, context)
        }

        if includedKinds.contains(.trigger) {
            async let sourceTriggers = metadataService.triggerReads(
                for: context.source,
                connection: context.sourceConnection,
                tables: sourceReads.map(\.table.name),
                readsCreationScopes: true
            )
            async let targetTriggers = metadataService.triggerReads(
                for: context.target,
                connection: context.targetConnection,
                tables: targetReads.map(\.table.name)
            )
            results += try await Self.compare(sourceTriggers, targetTriggers, with: diffEngine, context)
        }

        return results.filter { includedKinds.contains($0.identity.kind) }
    }

    private static func compare(
        _ source: [RoutineSourceRead],
        _ target: [RoutineSourceRead],
        with engine: SourceObjectDiffEngine,
        _ context: Context
    ) -> [CompareObjectResult] {
        engine.compare(
            source: source,
            target: target,
            sourceSchema: StructureCompareOptions.listedSchema(endpoint: context.source.schema, tableSchemas: source.map(\.schema)),
            targetSchema: StructureCompareOptions.listedSchema(endpoint: context.target.schema, tableSchemas: target.map(\.schema))
        )
    }

    private func structureStatements(_ context: Context) async throws -> [SyncStatement] {
        guard let report = session.report else { return [] }
        let snapshots = session.sourceSnapshots
        let selected = report.comparable.filter { session.action(for: $0) != .skip }
        if let refusal = selected.lazy.compactMap(\.scriptRefusal).first {
            throw CompareSyncError.unsupportedOperation(refusal)
        }
        try await refuseIfObjectsChanged(context, selected: selected, snapshots: snapshots)
        let tableOperations = selected.compactMap { result -> SchemaSyncOperation? in
            guard result.identity.kind == .table else { return nil }
            switch session.action(for: result) {
            case .skip: return nil
            case .create:
                guard let snapshot = snapshots[result.identity.qualifiedName] else { return nil }
                return .createTable(snapshot.placingReferences(
                    from: snapshot.schema ?? context.source.schema,
                    into: context.target.schema,
                    options: session.structureOptions
                ))
            case .drop:
                return .dropTable(name: result.identity.name, schema: result.identity.schema)
            case .alter:
                guard !result.changes.isEmpty else { return nil }
                return .alterTable(
                    name: result.identity.name, schema: result.identity.schema, changes: result.changes
                )
            }
        }
        /// The action is resolved before the closure, because the closure crosses an isolation
        /// boundary and the session is main-actor state.
        let sourceDefined = selected
            .filter { $0.identity.kind != .table }
            .map { (result: $0, action: session.action(for: $0)) }
        let foreignKeys = Self.structureForeignKeys(
            source: snapshots,
            in: Self.referenceNamespace(of: context.source),
            target: session.targetSnapshots,
            in: Self.referenceNamespace(of: context.target)
        )

        let targetSchema = context.target.scope.schema
        let options = session.structureOptions
        return try await DatabaseManager.shared.withMetadataDriver(scope: context.target.scope) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                throw CompareSyncError.unsupportedOperation(
                    String(localized: "The target driver cannot generate a sync script.")
                )
            }
            var statements = try SchemaSyncScriptBuilder(
                targetDriver: plugin, targetDatabaseType: driver.connection.type, targetSchema: targetSchema,
                options: options
            ).build(operations: tableOperations, foreignKeysByTable: foreignKeys)
            let sourceBuilder = SourceObjectSyncBuilder(
                targetDriver: plugin,
                targetDatabaseType: driver.connection.type,
                indexSchema: plugin.currentSchema,
                options: options
            )
            for entry in sourceDefined {
                statements += try sourceBuilder.build(for: entry.result, action: entry.action)
            }
            return statements
        }
    }

    /// The DDL is written from what the comparison saw, and nothing looks at either database again
    /// before it runs. A window left open while someone else works on the target is enough to
    /// produce a CREATE TABLE without a column added since, or a DROP of a table that was recreated
    /// with rows in it, both reported as success.
    private func refuseIfObjectsChanged(
        _ context: Context,
        selected: [CompareObjectResult],
        snapshots: [String: TableStructureSnapshot]
    ) async throws {
        let expected = StructureChangeGuard.inputs(
            for: selected, actions: { session.action(for: $0) }, sourceSnapshots: snapshots
        )
        guard !expected.isEmpty else { return }

        let verification = try await readAndCompareStructure(context)
        let actions = Dictionary(
            selected.map { ($0.id, session.action(for: $0)) }, uniquingKeysWith: { first, _ in first }
        )
        let actual = StructureChangeGuard.inputs(
            for: verification.report.comparable,
            actions: { actions[$0.id] ?? .skip },
            sourceSnapshots: verification.sourceSnapshots
        )
        let unreadable = Dictionary(
            verification.report.uncomparable.compactMap { result in
                result.comparisonError.map { (result.id, $0) }
            },
            uniquingKeysWith: { first, _ in first }
        )
        if let refusal = StructureChangeGuard.refusal(expected: expected, actual: actual, unreadable: unreadable) {
            throw refusal
        }
    }

    // MARK: - Foreign keys

    // What a catalog writes into `referencedSchema` for a key inside the endpoint: MySQL's database, PostgreSQL's schema.
    internal struct ReferenceNamespace {
        internal let name: String?

        internal init(endpoint: DatabaseEndpoint, supportsSchemas: Bool, supportsDatabases: Bool) {
            self.name = ObjectCopyNamespace.name(
                for: endpoint, supportsSchemas: supportsSchemas, supportsDatabases: supportsDatabases
            )
        }

        // Exact: on a case-sensitive MySQL server `Shop` and `shop` are two databases.
        internal func names(_ schema: String) -> Bool {
            schema == name
        }
    }

    internal static func referenceNamespace(of endpoint: DatabaseEndpoint) -> ReferenceNamespace {
        ReferenceNamespace(
            endpoint: endpoint,
            supportsSchemas: PluginManager.shared.supportsSchemaSwitching(for: endpoint.databaseType),
            supportsDatabases: PluginManager.shared.supportsDatabaseSwitching(for: endpoint.databaseType)
        )
    }

    // A dropped table exists only on the target, so its keys are read there.
    internal static func structureForeignKeys(
        source: [String: TableStructureSnapshot],
        in sourceNamespace: ReferenceNamespace,
        target: [String: TableStructureSnapshot],
        in targetNamespace: ReferenceNamespace
    ) -> [String: [PluginForeignKeyInfo]] {
        let targetOnly = target.filter { source[$0.key] == nil }
        return foreignKeyMap(from: source, in: sourceNamespace)
            .merging(foreignKeyMap(from: targetOnly, in: targetNamespace)) { sourceKeys, _ in sourceKeys }
    }

    internal static func foreignKeyMap(
        from snapshots: [String: TableStructureSnapshot],
        in namespace: ReferenceNamespace
    ) -> [String: [PluginForeignKeyInfo]] {
        var map: [String: [PluginForeignKeyInfo]] = [:]
        for snapshot in snapshots.values {
            let dependencies = dependencies(of: snapshot, ownSchema: snapshot.schema, in: namespace)
            guard !dependencies.isEmpty else { continue }
            map[snapshot.qualifiedName] = dependencies
        }
        return map
    }

    internal static func dependencies(
        of snapshot: TableStructureSnapshot,
        ownSchema: String?,
        in namespace: ReferenceNamespace
    ) -> [PluginForeignKeyInfo] {
        snapshot.foreignKeys.compactMap { foreignKey -> PluginForeignKeyInfo? in
            guard let column = foreignKey.columns.first,
                  let referencedColumn = foreignKey.referencedColumns.first else { return nil }
            var referencedSchema = foreignKey.referencedSchema ?? ownSchema
            // The listing leaves that namespace off its tables, so a key into it points at the child's own schema.
            if let named = referencedSchema, namespace.names(named) {
                referencedSchema = ownSchema
            }
            // The sort qualifies `referencedTable` with `referencedSchema`; pre-qualifying gave `public.public.orders`.
            return PluginForeignKeyInfo(
                name: foreignKey.name,
                column: column,
                referencedTable: foreignKey.referencedTable,
                referencedColumn: referencedColumn,
                referencedSchema: referencedSchema
            )
        }
    }
}
