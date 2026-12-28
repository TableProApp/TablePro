//
//  ObjectCopyPlanner.swift
//  TablePro
//
//  Resolves a request into the work the runner will do.
//
//  Everything the plan needs is read here, while nothing is being written, so
//  the sheet can show the DDL and every refusal before the user commits. The
//  reads go through `CompareMetadataService`, which routes them through
//  `DatabaseManager.withMetadataDriver` and so keeps them off the connection's
//  live interactive driver.
//
//  A driver is taken once per side rather than once per object: the target's
//  DDL for every table is built inside one scoped call, because a copy of a
//  hundred tables would otherwise take the session gate a hundred times.
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar

@MainActor
internal struct ObjectCopyPlanner {
    private let metadata: CompareMetadataService
    private let catalog: ObjectCopyCatalog
    private let manager: DatabaseManager

    internal init(
        metadata: CompareMetadataService = CompareMetadataService(),
        catalog: ObjectCopyCatalog = ObjectCopyCatalog(),
        manager: DatabaseManager = .shared
    ) {
        self.metadata = metadata
        self.catalog = catalog
        self.manager = manager
    }

    internal func plan(_ request: ObjectCopyRequest) async throws -> ObjectCopyPlan {
        let connections = try resolveConnections(request)
        try await manager.ensureConnected(connections.source)
        try await manager.ensureConnected(connections.target)
        try refuseUpFront(request)

        // One pass per source namespace. A database-level copy on PostgreSQL spans every schema,
        // and each schema's tables have to be read and written in their own scope: one read
        // against a nil schema answers only whatever the connection is currently on.
        var skipped: [ObjectCopySkip] = []
        var tableSteps: [ObjectCopyTableStep] = []
        var definitionSteps: [ObjectCopyDefinitionStep] = []
        var targetNamespaces: [String] = []
        // The target catalog is one read per distinct target endpoint, not one per source scope.
        // A copy into a chosen target resolves every scope to the same endpoint, so a database
        // with twelve schemas read the same catalog twelve times.
        var targetObjectsByEndpoint: [String: ObjectCopyTargetObjects] = [:]
        // Every scope is read and drafted before any index is named, because a table a later scope
        // replaces frees its index names for an earlier one: every drop runs before any create.
        var passes: [ScopePass] = []
        var isStructureReadPinned = true

        for scope in Self.scopes(of: request) {
            let names = Set(scope.objects.map(\.name))
            let sourceEndpoint = request.source.withSchema(scope.namespace)
            let targetEndpoint = request.target.withSchema(scope.targetNamespace(for: request))
            if let namespace = targetEndpoint.schema?.nilIfEmpty,
               !targetNamespaces.contains(where: { CatalogName.same($0, namespace) }) {
                targetNamespaces.append(namespace)
            }

            let (sourceReads, isPinned) = try await sourceTableReads(
                request, endpoint: sourceEndpoint, connection: connections.source, names: names
            )
            isStructureReadPinned = isStructureReadPinned && isPinned
            let targetReads = try await existingTargetReads(
                request, endpoint: targetEndpoint, connection: connections.target, names: names
            )
            var targetObjects = ObjectCopyTargetObjects([])
            // Only the definition steps and the index names read it, and only when structure takes
            // part, so a data-only copy never pays for a catalog it would discard unread.
            if request.content.includesStructure {
                if let cached = targetObjectsByEndpoint[CatalogName(targetEndpoint.id).exactKey] {
                    targetObjects = cached
                } else {
                    targetObjects = try await existingTargetObjects(
                        request, endpoint: targetEndpoint, connection: connections.target
                    )
                    targetObjectsByEndpoint[CatalogName(targetEndpoint.id).exactKey] = targetObjects
                }
            }

            var tableSkips: [ObjectCopySkip] = []
            let drafts = tableDrafts(
                request,
                scope: scope,
                sourceEndpoint: sourceEndpoint,
                targetEndpoint: targetEndpoint,
                sourceReads: sourceReads,
                targetReads: targetReads,
                skipped: &tableSkips
            )
            passes.append(ScopePass(
                scope: scope,
                sourceEndpoint: sourceEndpoint,
                sourceNamespace: ObjectCopyNamespace.name(for: sourceEndpoint),
                targetEndpoint: targetEndpoint,
                sourceReads: sourceReads,
                targetObjects: targetObjects,
                drafts: drafts,
                skipped: tableSkips
            ))
        }
        Self.dropTriggers(
            on: passes.flatMap { pass in
                pass.skipped.filter { $0.reason == Self.ambiguousInTarget }
                    .map { (namespace: pass.sourceNamespace, table: $0.selection.name) }
            },
            in: &passes, reason: Self.ambiguousInTarget
        )
        Self.refuseSharedTargets(&passes)
        let parentsFirst = Self.orderAcrossScopes(&passes)
        let drafts = passes.flatMap(\.drafts)
        var keysInside = Self.keysInside(
            passes.map { (namespace: $0.sourceNamespace, tables: $0.drafts.map(\.selection)) },
            reads: Dictionary(drafts.map { ($0.selection, $0.read) }, uniquingKeysWith: { first, _ in first }),
            created: Set(drafts.filter(\.writesStructure).map(\.selection)),
            rows: Dictionary(
                drafts.filter(\.copiesData).map { draft in
                    let scope = draft.rowScope
                    return (draft.selection, !VerbatimTransferScopes.filtersRows(scope) && scope?.rowLimit == nil)
                },
                uniquingKeysWith: { first, _ in first }
            )
        )

        skipped += passes.flatMap(\.skipped)
        // Every scope's definitions are settled before any is built, so two scopes that land in one target schema
        // cannot each claim its `v`, and before any table step, so a replaced table can say which triggers it loses.
        var pendingByPass: [[PendingDefinition]] = []
        for pass in passes {
            pendingByPass.append(try await pendingDefinitions(
                request, pass: pass, connection: connections.source, skipped: &skipped
            ))
        }
        Self.refuseSharedDefinitions(&pendingByPass, passes: passes, skipped: &skipped)
        // A trigger its table's DROP removes is not dropped on its own: a DROP the server refuses then leaves both.
        let droppedWithTable = Set(passes.flatMap { pass in
            pass.drafts.filter(\.dropsFirst).flatMap { draft in
                Self.removedTriggers(on: draft.targetTable, schema: draft.targetSchema, in: pass.targetObjects, recreated: [])
            }
        })
        var recreated: Set<ObjectCopySelection> = []
        for (pass, pending) in zip(passes, pendingByPass) {
            let built = try await buildDefinitionSteps(
                request, pending: pending, targetEndpoint: pass.targetEndpoint,
                droppedWithTable: droppedWithTable, skipped: &skipped
            )
            definitionSteps += built.steps
            recreated.formUnion(built.recreated)
        }
        let triggerNotes = Self.triggerRemovalNotes(passes: passes, recreated: recreated)

        // Every source scope of a copy to a chosen target lands in the one schema that was chosen,
        // so the names its indexes take are allocated across scopes, not afresh for each.
        var indexNamesByEndpoint: [String: Set<String>] = [:]
        for pass in passes {
            let endpoint = CatalogName(pass.targetEndpoint.id).exactKey
            var indexNames: Set<String>
            if let allocated = indexNamesByEndpoint[endpoint] {
                indexNames = allocated
            } else {
                indexNames = try await reservedIndexNames(
                    request,
                    endpoint: pass.targetEndpoint,
                    connection: connections.target,
                    targetObjects: pass.targetObjects,
                    drafts: passes.filter { CatalogName($0.targetEndpoint.id).exactKey == endpoint }.flatMap(\.drafts)
                )
            }
            tableSteps += try await buildTableSteps(
                request,
                drafts: pass.drafts,
                sourceEndpoint: pass.sourceEndpoint,
                targetEndpoint: pass.targetEndpoint,
                indexNames: &indexNames,
                notes: triggerNotes
            )
            indexNamesByEndpoint[endpoint] = indexNames
        }
        tableSteps.sort { parentsFirst($0.selection, $1.selection) }
        keysInside.rows = keysInside.rows && tableSteps.filter(\.copiesData).allSatisfy { $0.keyChecks != nil }

        return ObjectCopyPlan(
            request: request,
            createsDatabase: request.destination.createsDatabase,
            tableSteps: tableSteps,
            definitionSteps: definitionSteps,
            schemaStatements: try await buildSchemaStatements(request, namespaces: targetNamespaces),
            skipped: skipped,
            isStructureReadPinned: isStructureReadPinned,
            keysInside: keysInside,
            targetGrammar: SQLLexicalResolver.executionGrammar(
                for: request.target.databaseType, connectionId: request.target.connectionId
            )
        )
    }

    // One dependency order over every scope, so `app.orders` waits for `core.users`. Drafts reorder before any step
    // is built, since a sequence several tables share is created with the first.
    private static func orderAcrossScopes(
        _ passes: inout [ScopePass]
    ) -> (ObjectCopySelection, ObjectCopySelection) -> Bool {
        var reads: [ObjectCopySelection: TableStructureRead] = [:]
        for draft in passes.flatMap(\.drafts) {
            reads[draft.selection] = draft.read
        }
        let ordered = orderedByDependency(
            passes.map { (namespace: $0.sourceNamespace, tables: $0.drafts.map(\.selection)) },
            reads: reads
        )
        let rank = Dictionary(
            ordered.enumerated().map { ($0.element, $0.offset) }, uniquingKeysWith: { first, _ in first }
        )
        let parentsFirst = { (lhs: ObjectCopySelection, rhs: ObjectCopySelection) in
            (rank[lhs] ?? .max) < (rank[rhs] ?? .max)
        }
        for index in passes.indices {
            passes[index].drafts.sort { parentsFirst($0.selection, $1.selection) }
        }
        return parentsFirst
    }

    private func sourceTableReads(
        _ request: ObjectCopyRequest,
        endpoint: DatabaseEndpoint,
        connection: DatabaseConnection,
        names: Set<String>
    ) async throws -> (reads: [TableStructureRead], isPinned: Bool) {
        guard request.content.includesStructure,
              VerbatimTransferScopes.isSameEngine(
                  source: request.source.databaseType, target: request.target.databaseType
              ) else {
            let reads = try await metadata.tableReads(
                for: endpoint, connection: connection, includeViews: true, names: names
            )
            return (reads, false)
        }
        try await manager.ensureConnected(connection)
        let schema = endpoint.schema
        let databaseType = endpoint.databaseType
        return try await manager.withMetadataDriver(scope: endpoint.scope) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else { return ([], false) }
            return try await Self.pinnedTableReads(
                names: names, schema: schema, databaseType: databaseType, using: plugin
            )
        }
    }

    // Only for a database the run creates: a duplicate keeps the source's schema names, which it does not have yet.
    private func buildSchemaStatements(
        _ request: ObjectCopyRequest,
        namespaces: [String]
    ) async throws -> [SyncStatement] {
        guard request.destination.createsDatabase, !namespaces.isEmpty else { return [] }
        return try await manager.withMetadataDriver(
            scope: targetScope(request, endpoint: request.target)
        ) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else { return [] }
            let scriptText = SQLScriptText(
                databaseType: driver.connection.type,
                grammar: SQLLexicalResolver.readings(
                    for: driver.connection.type, session: driver.sessionLexicalState
                ).execution
            )
            return try namespaces.flatMap { name -> [SyncStatement] in
                guard let sql = plugin.createSchemaStatement(name: name) else { return [] }
                let summary = String(format: String(localized: "Create schema %@"), name)
                guard let statements = scriptText.sendableStatements(ofForeignText: sql) else {
                    throw CompareSyncError.severalStatements(in: name)
                }
                return statements.map { statement in
                    SyncStatement(sql: statement, objectName: name, summary: summary)
                }
            }
        }
    }

    // The selected objects grouped by the namespace they were found in.
    internal struct Scope {
        internal let namespace: String?
        internal let objects: [ObjectCopySelection]

        // Where this namespace's objects land. A duplicate keeps every schema name, so its
        // objects go into a schema of the same name in the new database; a copy to a chosen
        // target puts them all in the schema that was chosen.
        internal func targetNamespace(for request: ObjectCopyRequest) -> String? {
            request.destination.createsDatabase ? namespace : request.target.schema
        }
    }

    // What one scope read and decided, held until every scope has been drafted.
    private struct ScopePass {
        var scope: Scope
        let sourceEndpoint: DatabaseEndpoint
        // The engine's own namespace, not the endpoint's schema. MySQL reports no schema on a
        // table while its foreign keys carry the database name, so ordering by the schema alone
        // matched no edge and fell through to alphabetical order.
        let sourceNamespace: String?
        let targetEndpoint: DatabaseEndpoint
        let sourceReads: [TableStructureRead]
        let targetObjects: ObjectCopyTargetObjects
        var drafts: [ObjectCopyTableDraft]
        var skipped: [ObjectCopySkip]
    }

    nonisolated internal static func scopes(of request: ObjectCopyRequest) -> [Scope] {
        // By bytes: two spellings of a schema String equates are two schemas to the server.
        var order: [CatalogName] = []
        var grouped: [CatalogName: [ObjectCopySelection]] = [:]
        for object in request.objects {
            let key = CatalogName(object.schema ?? "")
            if grouped[key] == nil { order.append(key) }
            grouped[key, default: []].append(object)
        }
        return order.map { Scope(namespace: $0.text.isEmpty ? nil : $0.text, objects: grouped[$0] ?? []) }
    }

    // MARK: - Refusals

    private struct Connections {
        let source: DatabaseConnection
        let target: DatabaseConnection
    }

    private func resolveConnections(_ request: ObjectCopyRequest) throws -> Connections {
        let saved = ConnectionStorage.shared.loadConnections()
        guard let source = saved.first(where: { $0.id == request.source.connectionId }) else {
            throw ObjectCopyError.refused(missingConnection(request.source))
        }
        guard let target = saved.first(where: { $0.id == request.target.connectionId }) else {
            throw ObjectCopyError.refused(missingConnection(request.target))
        }
        return Connections(source: source, target: target)
    }

    private func missingConnection(_ endpoint: DatabaseEndpoint) -> String {
        String(format: String(localized: "%@ is no longer a saved connection."), endpoint.connectionName)
    }

    private func refuseUpFront(_ request: ObjectCopyRequest) throws {
        if let reason = ObjectCopyEligibility.targetRefusal(request.target) {
            throw ObjectCopyError.refused(reason)
        }
        if !request.destination.createsDatabase,
           let reason = ObjectCopyEligibility.sameObjectRefusal(source: request.source, target: request.target) {
            throw ObjectCopyError.refused(reason)
        }
        if let reason = ObjectCopyEligibility.engineRefusal(
            from: request.source.databaseType,
            to: request.target.databaseType,
            sourceLanguage: PluginManager.shared.editorLanguage(for: request.source.databaseType),
            targetLanguage: PluginManager.shared.editorLanguage(for: request.target.databaseType),
            sourceSession: manager.driver(for: request.source.connectionId)?.sessionLexicalState,
            targetSession: manager.driver(for: request.target.connectionId)?.sessionLexicalState
        ) {
            throw ObjectCopyError.refused(reason)
        }
        guard request.content.includesData else { return }
        if let reason = concurrentReadRefusal(source: request.source, target: request.target) {
            throw ObjectCopyError.refused(reason)
        }
    }

    internal func concurrentReadRefusal(source: DatabaseEndpoint, target: DatabaseEndpoint) -> String? {
        CompareRowService(manager: manager)
            .concurrentReadRefusal(source: source, target: target)
            .map { ObjectCopyEligibility.concurrentReadMessage(for: $0, source: source, target: target) }
    }


    // A database this run is about to create holds nothing, and asking a driver about a database
    // that does not exist yet is an error rather than an empty answer.
    private func existingTargetReads(
        _ request: ObjectCopyRequest,
        endpoint: DatabaseEndpoint,
        connection: DatabaseConnection,
        names: Set<String>
    ) async throws -> [TableStructureRead] {
        guard !request.destination.createsDatabase else { return [] }
        return try await metadata.tableReads(
            for: endpoint, connection: connection, includeViews: true, names: names
        )
    }

    // Keyed by kind and name: `tableReads` holds only tables and views, and a table and a trigger may share a name.
    private func existingTargetObjects(
        _ request: ObjectCopyRequest,
        endpoint: DatabaseEndpoint,
        connection: DatabaseConnection
    ) async throws -> ObjectCopyTargetObjects {
        guard !request.destination.createsDatabase else { return ObjectCopyTargetObjects([]) }
        let listing = try await catalog.listing(in: endpoint, connection: connection)
        return ObjectCopyTargetObjects(
            listing.objects,
            unlisted: listing.unlisted,
            routinesShareOneNamespace: manager.driver(for: request.target.connectionId)?.routinesShareOneNamespace ?? true
        )
    }

    // Index names a target schema holds, minus those a replaced table frees; read only when a named index is created.
    private func reservedIndexNames(
        _ request: ObjectCopyRequest,
        endpoint: DatabaseEndpoint,
        connection: DatabaseConnection,
        targetObjects: ObjectCopyTargetObjects,
        drafts: [ObjectCopyTableDraft]
    ) async throws -> Set<String> {
        let occupied = ObjectCopyIndexNames.occupied(
            by: targetObjects.all, in: request.target.databaseType
        )
        let namesAnIndex = drafts.contains { draft in
            draft.writesStructure && draft.targetStructure.indexes.contains { !$0.isPrimary }
        }
        guard namesAnIndex else { return occupied }
        let existing = try await existingTargetIndexes(request, endpoint: endpoint, connection: connection)
        let replaced = Set(drafts.filter(\.dropsFirst).map { CatalogName($0.targetTable) })
        return occupied.union(ObjectCopyIndexNames.kept(existing, droppingFirst: replaced))
    }

    // Where the target keeps one namespace of index names per schema, an index on any of its
    // tables can refuse a copied one of the same name, including a table the copy never reads.
    private func existingTargetIndexes(
        _ request: ObjectCopyRequest,
        endpoint: DatabaseEndpoint,
        connection: DatabaseConnection
    ) async throws -> [CatalogName: [String]] {
        guard !request.destination.createsDatabase,
              ObjectCopyIndexNames.sharesOneNamespace(request.target.databaseType)
        else { return [:] }
        return try await catalog.indexNames(in: endpoint, connection: connection)
    }

    // Folds pairs that share a namespace (view and materialized view, and procedure and function where the target
    // keeps them in one); overloads and same-named triggers on two tables stay apart.
    nonisolated internal static func objectKey(
        for selection: ObjectCopySelection, routinesShareOneNamespace: Bool = true
    ) -> String {
        [family(of: selection.kind, routinesShareOneNamespace: routinesShareOneNamespace),
         selection.name, selection.signature ?? "", selection.owner ?? ""]
            .map { CatalogName($0.lowercased()).exactKey }
            .joined(separator: "\u{1F}")
    }

    // `objectKey` without the case fold, so `K` and Kelvin `\u{212A}`, which both fold to `k`, stay two objects.
    nonisolated internal static func exactObjectKey(
        for selection: ObjectCopySelection, routinesShareOneNamespace: Bool = true
    ) -> String {
        ([family(of: selection.kind, routinesShareOneNamespace: routinesShareOneNamespace)]
            + [selection.name, selection.signature ?? "", selection.owner ?? ""].map { CatalogName($0).exactKey })
            .joined(separator: "\u{1F}")
    }

    // MySQL keeps function `calc` and procedure `calc` apart, so a function paired with the procedure dropped it.
    nonisolated internal static func family(of kind: CompareObjectKind, routinesShareOneNamespace: Bool) -> String {
        switch kind {
        case .view, .materializedView: return "view"
        case .procedure, .function: return routinesShareOneNamespace ? "routine" : kind.rawValue
        default: return kind.rawValue
        }
    }

    // MARK: - Tables

    private func tableDrafts(
        _ request: ObjectCopyRequest,
        scope: Scope,
        sourceEndpoint: DatabaseEndpoint,
        targetEndpoint: DatabaseEndpoint,
        sourceReads: [TableStructureRead],
        targetReads: [TableStructureRead],
        skipped: inout [ObjectCopySkip]
    ) -> [ObjectCopyTableDraft] {
        var reads: [ObjectCopySelection: TableStructureRead] = [:]
        let sourceMatches = matches(scope.objects, in: sourceReads)
        let targetPairing = Self.pairing(
            scope.objects.filter { $0.kind.carriesRows }, targetReads, name: \.table.name,
            rivals: sourceReads.map { ObjectCopySelection(kind: .table, name: $0.table.name, schema: nil) }
        )
        let targetMatches = Dictionary(targetPairing.pairs, uniquingKeysWith: { first, _ in first })
        let ambiguousTargets = Set(targetPairing.ambiguous)
        for selection in scope.objects.filter({ $0.kind.carriesRows }) {
            // First, so the reason names the ambiguity and its triggers are left out with it.
            if ambiguousTargets.contains(selection) {
                skipped.append(ObjectCopySkip(selection: selection, reason: Self.ambiguousInTarget))
                continue
            }
            guard let read = sourceMatches[selection] else {
                skipped.append(ObjectCopySkip(selection: selection, reason: Self.missingInSource))
                continue
            }
            guard read.sourceSnapshot != nil else {
                skipped.append(ObjectCopySkip(selection: selection, reason: read.failure ?? Self.unreadable))
                continue
            }
            reads[selection] = read
        }
        guard !reads.isEmpty else { return [] }

        // In the user's own order, not `reads.keys`: Swift seeds Dictionary hashing per process, so
        // the tie-break between unrelated tables changed on every launch and shuffled the approved
        // script. `orderAcrossScopes` sorts them once every scope is read.
        var drafts: [ObjectCopyTableDraft] = []
        let targetServerVersion = manager.driver(for: request.target.connectionId)?.serverVersion
        for selection in scope.objects {
            guard let read = reads.removeValue(forKey: selection), let snapshot = read.sourceSnapshot else { continue }
            let targetRead = targetMatches[selection]
            let existsInTarget = targetRead != nil
            if existsInTarget, request.existingPolicy == .skip {
                skipped.append(ObjectCopySkip(selection: selection, reason: Self.alreadyThere))
                continue
            }
            // A table the target lists but cannot describe leaves the copy guessing which of its
            // columns are writable, so it is refused rather than written to blind. Replacing its
            // structure outright needs nothing from it and still goes ahead.
            if existsInTarget, targetRead?.snapshot == nil, request.existingPolicy != .replace {
                skipped.append(ObjectCopySkip(
                    selection: selection, reason: targetRead?.failure ?? Self.targetUnreadable
                ))
                continue
            }
            drafts.append(ObjectCopyTableDraft(
                selection: selection,
                read: read,
                snapshot: snapshot,
                targetSnapshot: targetRead?.snapshot,
                targetColumns: targetRead?.columns ?? [],
                existsInTarget: existsInTarget,
                sourceSchema: sourceEndpoint.schema ?? read.table.schema,
                targetSchema: targetEndpoint.schema,
                targetServerVersion: targetServerVersion,
                request: request
            ))
        }
        return drafts
    }

    private func buildTableSteps(
        _ request: ObjectCopyRequest,
        drafts: [ObjectCopyTableDraft],
        sourceEndpoint: DatabaseEndpoint,
        targetEndpoint: DatabaseEndpoint,
        indexNames: inout Set<String>,
        notes: [ObjectCopySelection: String] = [:]
    ) async throws -> [ObjectCopyTableStep] {
        guard !drafts.isEmpty else { return [] }

        let sourceParts = try await readSourceParts(drafts, endpoint: sourceEndpoint)
        let ddl = try await buildTargetDDL(
            drafts,
            indexNames: &indexNames,
            request: request,
            targetEndpoint: targetEndpoint,
            sourceNamespace: ObjectCopyNamespace.name(for: sourceEndpoint),
            targetNamespace: ObjectCopyNamespace.name(for: targetEndpoint)
        )
        let serverSide = try await buildServerSideInserts(
            drafts, request: request, sourceEndpoint: sourceEndpoint, targetEndpoint: targetEndpoint
        )
        let identityInserts = try await buildIdentityInserts(drafts, request: request, targetEndpoint: targetEndpoint)
        return drafts.map { draft in
            let parts = sourceParts[draft.selection.id]
            let statements = ddl[draft.selection.id] ?? ObjectCopyTableDDL()
            return ObjectCopyTableStep(
                selection: draft.selection,
                dropStatements: statements.drop,
                sequenceStatements: Self.sequenceStatements(
                    draft.isCrossEngine ? [] : (parts?.sequences ?? []), table: draft.targetTable
                ),
                createStatements: statements.create,
                truncateStatements: statements.truncate,
                columns: draft.targetColumns,
                targetColumnTypeNames: draft.targetColumnTypeNames,
                primaryKeyColumns: draft.snapshot.primaryKeyColumns,
                sourceQuery: parts?.query ?? "",
                valueTypeColumns: parts?.valueTypeColumns ?? [],
                targetTable: draft.targetTable,
                targetSchema: draft.targetSchema,
                estimatedRows: parts?.estimatedRows,
                copiesData: draft.copiesData,
                copiesIdentityColumn: draft.copiesIdentityColumn,
                conversionNotes: draft.conversionNotes,
                coercer: draft.coercer,
                serverSideInsert: draft.copiesData ? serverSide[draft.selection.id] : nil,
                hasRowFilter: VerbatimTransferScopes.filtersRows(draft.rowScope),
                note: [draft.note, notes[draft.selection]].compactMap { $0 }.joined(separator: " ").nilIfEmpty,
                keyChecks: statements.keyChecks,
                rollsBack: draft.rollsBack,
                columnChoices: draft.columnChoices,
                identityInsert: identityInserts[draft.selection.id],
                identityRestartStatements: draft.copiesData ? statements.identityRestart : []
            )
        }
    }

    private struct SourceParts: Sendable {
        let query: String
        let valueTypeColumns: [Int]
        let estimatedRows: Int?
        let sequences: [String]
    }

    // Only when both ends are one connection, so the target's quoting is the source's; nothing opens unless a table qualifies.
    private func buildServerSideInserts(
        _ drafts: [ObjectCopyTableDraft],
        request: ObjectCopyRequest,
        sourceEndpoint: DatabaseEndpoint,
        targetEndpoint: DatabaseEndpoint
    ) async throws -> [String: SyncStatement] {
        guard ObjectCopyServerSideInsert.isEligible(source: sourceEndpoint, target: targetEndpoint) else {
            return [:]
        }
        let inputs = drafts.filter(\.copiesData).map { draft in
            (
                id: draft.selection.id,
                table: draft.targetTable,
                input: ObjectCopyServerSideInsert.Input(
                    source: sourceEndpoint,
                    target: targetEndpoint,
                    sourceTable: draft.snapshot.name,
                    sourceSchema: draft.sourceSchema,
                    targetTable: draft.targetTable,
                    targetSchema: draft.targetSchema,
                    sourceColumns: draft.sourceColumns,
                    targetColumns: draft.targetColumns,
                    scope: draft.rowScope,
                    overridesSystemValue: draft.identityInsert == .overridingSystemValue
                )
            )
        }
        guard !inputs.isEmpty else { return [:] }

        return try await manager.withMetadataDriver(
            scope: targetScope(request, endpoint: targetEndpoint)
        ) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                throw ObjectCopyError.refused(Self.noTargetDriver)
            }
            var statements: [String: SyncStatement] = [:]
            for input in inputs {
                guard let sql = ObjectCopyServerSideInsert.statement(input.input, driver: plugin) else {
                    continue
                }
                statements[input.id] = SyncStatement(
                    sql: sql,
                    objectName: input.table,
                    summary: String(
                        format: String(localized: "Copy rows into %@ on the server"), input.table
                    )
                )
            }
            return statements
        }
    }

    // The target's driver quotes the table as it does in the INSERT, so it is leased only for an engine that names it.
    internal func buildIdentityInserts(
        _ drafts: [ObjectCopyTableDraft],
        request: ObjectCopyRequest,
        targetEndpoint: DatabaseEndpoint
    ) async throws -> [String: ObjectCopyIdentityInsert] {
        var inserts: [String: ObjectCopyIdentityInsert] = [:]
        var sessionTables: [(id: String, table: String, schema: String?)] = []
        for draft in drafts {
            switch draft.identityInsert {
            case .overridingSystemValue:
                inserts[draft.selection.id] = .overridingSystemValue
            case .identityInsertSession:
                sessionTables.append((draft.selection.id, draft.targetTable, draft.targetSchema))
            case nil:
                break
            }
        }
        guard !sessionTables.isEmpty else { return inserts }
        let tables = sessionTables
        let databaseType = targetEndpoint.databaseType
        let statements = try await manager.withMetadataDriver(
            scope: targetScope(request, endpoint: targetEndpoint)
        ) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                throw ObjectCopyError.refused(Self.noTargetDriver)
            }
            return tables.map { entry in
                ExplicitIdentityInsert.sessionStatements(for: SchemaQualifiedName.render(
                    name: entry.table, schema: entry.schema, databaseType: databaseType, quote: plugin.quoteIdentifier
                ))
            }
        }
        for (entry, statement) in zip(tables, statements) { inserts[entry.id] = .session(statement) }
        return inserts
    }

    // One scoped call for every table, because each `withMetadataDriver` either leases a pooled
    // connection or takes the session gate.
    private func readSourceParts(
        _ drafts: [ObjectCopyTableDraft],
        endpoint: DatabaseEndpoint
    ) async throws -> [String: SourceParts] {
        // The source's own spellings, which are not always the target's: a case-insensitive
        // match can pair `Orders.UserID` with `orders.userid`, and quoting the source's spelling
        // into the target's INSERT names a column that engine does not have.
        let inputs = drafts.map {
            (
                id: $0.selection.id,
                table: $0.snapshot.name,
                schema: $0.sourceSchema,
                columns: $0.sourceColumns,
                typedColumns: $0.typedColumns,
                copiesData: $0.copiesData,
                // A sequence is read only where its `CREATE SEQUENCE` could run. Across engines it
                // is the source's own DDL, and the column that defaulted from it already carries
                // the target's own generated-key attribute instead.
                writesStructure: $0.writesStructure && !$0.isCrossEngine,
                scope: $0.rowScope
            )
        }
        guard inputs.contains(where: { $0.copiesData || $0.writesStructure }) else { return [:] }
        return try await manager.withMetadataDriver(scope: endpoint.scope, workload: .bulk) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                throw ObjectCopyError.refused(Self.noSourceDriver)
            }
            var parts: [String: SourceParts] = [:]
            // A sequence several tables default from is created once, under the first of them,
            // which the dependency order has already put ahead of the rest.
            var claimedSequences: Set<String> = []
            for input in inputs {
                try Task.checkCancellation()
                var query = ""
                var valueTypeColumns: [Int] = []
                var estimatedRows: Int?
                // Only the tables whose rows are actually copied. Teradata implements the row
                // estimate as `SELECT COUNT(*)`, so preparing every draft made reviewing a
                // structure-only copy scan every table it named.
                if input.copiesData {
                    let types = input.typedColumns.compactMap { column in
                        plugin.valueTypeExpression(
                            forColumn: input.columns[column.index], typeName: column.sourceTypeName
                        ).map { (index: column.index, item: $0) }
                    }
                    valueTypeColumns = types.map(\.index)
                    query = ObjectCopySelectQuery.build(
                        columns: input.columns, addedItems: types.map(\.item), table: input.table, schema: input.schema,
                        driver: plugin, databaseType: driver.connection.type, scope: input.scope
                    )
                    let counted = (try? await plugin.fetchApproximateRowCount(
                        table: input.table, schema: input.schema
                    )) ?? nil
                    // The driver counts the whole table: a limit caps the estimate, and a WHERE withholds it.
                    estimatedRows = Self.estimate(
                        counted, scope: input.scope
                    )
                }
                var sequences: [String] = []
                if input.writesStructure {
                    let found = (try? await plugin.fetchDependentSequences(
                        table: input.table, schema: input.schema
                    )) ?? []
                    for sequence in found
                    where claimedSequences.insert(CatalogName(sequence.name).exactKey).inserted {
                        sequences += SQLStatementScanner.allStatements(
                            in: sequence.ddl, grammar: driver.connection.type.lexicalGrammar
                        )
                    }
                }
                parts[input.id] = SourceParts(
                    query: query, valueTypeColumns: valueTypeColumns, estimatedRows: estimatedRows,
                    sequences: sequences
                )
            }
            return parts
        }
    }

    // What the progress bar counts this table against. Nil for a filtered table, because the only
    // count the driver has is of every row, and a bar that can never fill reads as a stall.
    nonisolated internal static func estimate(_ counted: Int?, scope: PluginExportRowScope?) -> Int? {
        guard let scope else { return counted }
        guard scope.sanitizedFilter.isEmpty else { return scope.rowLimit }
        guard let limit = scope.rowLimit else { return counted }
        guard let counted else { return limit }
        return min(counted, limit)
    }

    // A PostgreSQL SERIAL default names its sequence: without it the CREATE fails, or the copy shares the source's keys.
    nonisolated internal static func sequenceStatements(
        _ sql: [String],
        table: String
    ) -> [SyncStatement] {
        sql.map { statement in
            SyncStatement(
                sql: statement,
                objectName: table,
                summary: String(format: String(localized: "Create the sequences %@ defaults from"), table)
            )
        }
    }

    private func buildTargetDDL(
        _ drafts: [ObjectCopyTableDraft],
        indexNames: inout Set<String>,
        request: ObjectCopyRequest,
        targetEndpoint: DatabaseEndpoint,
        sourceNamespace: String?,
        targetNamespace: String?
    ) async throws -> [String: ObjectCopyTableDDL] {
        let created = drafts.filter(\.writesStructure)
        let placed = ObjectCopyIndexNames.placed(
            created.map(\.targetStructure),
            avoiding: &indexNames,
            from: request.source.databaseType,
            to: request.target.databaseType
        )
        let structures = Dictionary(
            zip(created.map(\.selection.id), placed), uniquingKeysWith: { first, _ in first }
        )
        let inputs = drafts.map {
            ObjectCopyDDLInput(
                id: $0.selection.id,
                // The translated structure, so the `CREATE TABLE` the target driver writes names
                // types that engine has. Identical to the source's within one type family.
                snapshot: Self.retargeted(
                    structures[$0.selection.id] ?? $0.targetStructure,
                    from: sourceNamespace,
                    to: targetNamespace,
                    schema: $0.targetSchema
                ),
                targetTable: $0.targetTable,
                targetSchema: $0.targetSchema,
                writesStructure: $0.writesStructure,
                dropsFirst: $0.dropsFirst,
                emptiesFirst: $0.emptiesFirst,
                // Rolling back is only promised where the run wraps the table in a transaction,
                // and TRUNCATE commits implicitly on engines that offer it without transactional
                // DDL, so a promise of rollback has to be kept with DELETE.
                clearsWithDelete: request.wrapEachTableInTransaction
                    && request.errorHandling != .skipAndContinue,
                identityRestartColumns: $0.identityRestartColumns
            )
        }
        guard inputs.contains(where: \.needsTargetDriver) else { return [:] }

        return try await manager.withMetadataDriver(scope: targetScope(request, endpoint: targetEndpoint)) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                throw ObjectCopyError.refused(Self.noTargetDriver)
            }
            var result: [String: ObjectCopyTableDDL] = [:]
            for input in inputs {
                try Task.checkCancellation()
                let builder = SchemaSyncScriptBuilder(
                    targetDriver: plugin, targetDatabaseType: driver.connection.type, targetSchema: input.targetSchema
                )
                var ddl = ObjectCopyTableDDL()
                if input.dropsFirst {
                    ddl.drop = Self.dropStatements(
                        table: input.snapshot.name,
                        schema: input.targetSchema,
                        builder: builder,
                        driver: plugin,
                        databaseType: driver.connection.type
                    )
                }
                if input.writesStructure {
                    ddl.create = try builder.build(
                        operations: [.createTable(input.snapshot)], foreignKeysByTable: [:]
                    )
                    ddl.keyChecks = Self.keyChecks(
                        for: input.snapshot, schema: input.targetSchema, driver: plugin, databaseType: driver.connection.type
                    )
                }
                if input.emptiesFirst {
                    ddl.truncate = try Self.emptyStatements(
                        table: input.snapshot.name,
                        schema: input.targetSchema,
                        prefersDelete: input.clearsWithDelete,
                        driver: plugin,
                        databaseType: driver.connection.type
                    )
                }
                ddl.identityRestart = ObjectCopyTableDDL.identityRestart(
                    table: input.targetTable, schema: input.targetSchema,
                    columns: input.identityRestartColumns, driver: plugin
                )
                result[input.id] = ddl
            }
            return result
        }
    }

    // `dropObjectStatement` defaults to nil on every core driver, so Replace falls back to a quoted DROP TABLE.
    nonisolated private static func dropStatements(
        table: String,
        schema: String?,
        builder: SchemaSyncScriptBuilder,
        driver: any PluginDatabaseDriver,
        databaseType: DatabaseType
    ) -> [SyncStatement] {
        let generated = (try? builder.build(
            operations: [.dropTable(name: table, schema: schema)], foreignKeysByTable: [:]
        )) ?? []
        guard generated.isEmpty else { return generated }
        let target = SchemaQualifiedName.render(
            name: table, schema: schema, databaseType: databaseType, quote: driver.quoteIdentifier
        )
        return [SyncStatement(
            sql: "DROP TABLE \(target)",
            objectName: table,
            summary: String(format: String(localized: "Drop table %@"), table),
            hazards: SyncSafetyClassifier().hazards(forDropping: table)
        )]
    }

    // Keys naming the source's schema move to the target's, so the copy isn't wired to the original; a third schema stays.
    nonisolated internal static func retargeted(
        _ snapshot: TableStructureSnapshot,
        from sourceSchema: String?,
        to targetSchema: String?,
        schema: String? = nil
    ) -> TableStructureSnapshot {
        let placedSchema = schema ?? targetSchema
        // Hoisted out of the map: it names neither the key nor the snapshot, so a copy that stays
        // in one namespace has nothing to move and can say so once instead of per foreign key.
        let movesReferences = !ObjectCopyNamespace.isSame(sourceSchema, targetSchema)
        let foreignKeys = !movesReferences ? snapshot.foreignKeys : snapshot.foreignKeys.map { key in
            let referenced = key.referencedSchema ?? ""
            guard referenced.isEmpty || ObjectCopyNamespace.isSame(referenced, sourceSchema) else { return key }
            var moved = key
            moved.referencedSchema = targetSchema
            return moved
        }
        return TableStructureSnapshot(
            name: snapshot.name,
            schema: placedSchema,
            columns: snapshot.columns,
            indexes: snapshot.indexes,
            foreignKeys: foreignKeys,
            engine: snapshot.engine,
            charset: snapshot.charset,
            collation: snapshot.collation
        )
    }

    // Turning the target's checks back on checks nothing already written, so a copy that wrote
    // with them off counts what each key would have refused before it commits. Nil when a key's
    // columns do not pair up, since that one could not be checked.
    nonisolated static func keyChecks(
        for snapshot: TableStructureSnapshot,
        schema: String?,
        driver: any PluginDatabaseDriver,
        databaseType: DatabaseType
    ) -> [ObjectCopyKeyCheck]? {
        keyChecks(
            on: snapshot.name, foreignKeys: snapshot.foreignKeys, schema: schema, driver: driver, databaseType: databaseType
        )
    }

    nonisolated static func keyChecks(
        on table: String,
        foreignKeys: [EditableForeignKeyDefinition],
        schema: String?,
        driver: any PluginDatabaseDriver,
        databaseType: DatabaseType
    ) -> [ObjectCopyKeyCheck]? {
        let quote = driver.quoteIdentifier
        let child = SchemaQualifiedName.render(name: table, schema: schema, databaseType: databaseType, quote: quote)
        var checks: [ObjectCopyKeyCheck] = []
        for key in foreignKeys {
            guard !key.columns.isEmpty, key.columns.count == key.referencedColumns.count else { return nil }
            let parent = SchemaQualifiedName.render(
                name: key.referencedTable, schema: key.referencedSchema ?? schema, databaseType: databaseType, quote: quote
            )
            // A key with any column NULL holds nothing, the way MATCH SIMPLE reads it.
            let present = key.columns.map { "c.\(quote($0)) IS NOT NULL" }.joined(separator: " AND ")
            let matches = zip(key.columns, key.referencedColumns)
                .map { "p.\(quote($1)) = c.\(quote($0))" }
                .joined(separator: " AND ")
            checks.append(ObjectCopyKeyCheck(
                constraint: key.name,
                sql: "SELECT COUNT(*) FROM \(child) c WHERE \(present) AND NOT EXISTS (SELECT 1 FROM \(parent) p WHERE \(matches))"
            ))
        }
        return checks
    }

    // DELETE where the run promises a rollback: TRUNCATE commits implicitly where DDL is not transactional.
    nonisolated static func emptyStatements(
        table: String,
        schema: String?,
        prefersDelete: Bool,
        driver: any PluginDatabaseDriver,
        databaseType: DatabaseType
    ) throws -> [SyncStatement] {
        let qualified = SchemaQualifiedName.render(
            name: table, schema: schema, databaseType: databaseType, quote: driver.quoteIdentifier
        )
        let truncate = prefersDelete
            ? nil
            : driver.truncateTableStatements(table: table, schema: schema, cascade: false)?.first
        let sql = truncate ?? driver.rowDeleteStatement(table: qualified, predicate: nil) ?? "DELETE FROM \(qualified)"
        let summary = String(format: String(localized: "Empty %@ before copying"), table)
        let hazards = [SyncHazard(
            kind: .dataLoss,
            severity: .refusedByDefault,
            explanation: String(
                format: String(localized: "Every row already in %@ is removed."), table
            )
        )]
        let grammar = SQLLexicalResolver.readings(for: databaseType, session: driver.sessionLexicalState).execution
        guard let statements = SQLScriptText(databaseType: databaseType, grammar: grammar)
            .sendableStatements(ofForeignText: sql)
        else { throw CompareSyncError.severalStatements(in: table) }
        return statements.map { statement in
            SyncStatement(sql: statement, objectName: table, summary: summary, hazards: hazards)
        }
    }

    // MARK: - Views, routines and triggers

    // One selected view, routine or trigger the plan means to create, and the target object it replaces.
    internal struct PendingDefinition {
        let selection: ObjectCopySelection
        let definition: String
        let read: RoutineSourceRead
        let target: ObjectCopySelection?
    }

    // Reads each definition and decides which go ahead, before any statement is built.
    private func pendingDefinitions(
        _ request: ObjectCopyRequest,
        pass: ScopePass,
        connection: DatabaseConnection,
        skipped: inout [ObjectCopySkip]
    ) async throws -> [PendingDefinition] {
        let selections = pass.scope.objects.filter { $0.kind.isSourceDefined }
        guard !selections.isEmpty else { return [] }
        guard request.content.includesStructure else {
            skipped += selections.map { ObjectCopySkip(selection: $0, reason: Self.structureOnlyObject) }
            return []
        }
        let sourceEndpoint = pass.sourceEndpoint
        let targetObjects = pass.targetObjects
        let sourceNamespace = ObjectCopyNamespace.name(for: sourceEndpoint)
        let targetNamespace = ObjectCopyNamespace.name(for: pass.targetEndpoint)

        // Asked before the namespace question and for the same reason: it depends on the two
        // engines alone, so one skip per object here costs nothing while reading every body first
        // and discarding all of them costs a round trip per object.
        if let reason = ObjectCopyEligibility.definitionEngineRefusal(
            from: request.source.databaseType,
            to: request.target.databaseType,
            sourceSession: manager.driver(for: request.source.connectionId)?.sessionLexicalState,
            targetSession: manager.driver(for: request.target.connectionId)?.sessionLexicalState
        ) {
            skipped += selections.map { ObjectCopySkip(selection: $0, reason: reason) }
            return []
        }

        // Asked once per scope before any body is read: the answer depends only on the two namespaces.
        guard ObjectCopyEligibility.canCopyDefinition(
            sourceNamespace: sourceNamespace, targetNamespace: targetNamespace
        ) else {
            skipped += selections.map {
                ObjectCopySkip(selection: $0, reason: ObjectCopyEligibility.definitionNamespaceRefusal)
            }
            return []
        }

        let definitionReads = try await sourceDefinitions(
            sourceEndpoint: sourceEndpoint,
            selections: selections,
            sourceReads: pass.sourceReads,
            connection: connection
        )
        let targetScriptText = SQLScriptText(
            databaseType: request.target.databaseType,
            grammar: SQLLexicalResolver.executionGrammar(
                for: request.target.databaseType, connectionId: request.target.connectionId
            )
        )
        var targetMatch = targetObjects.matched(selections)
        let ambiguousInTarget = Set(targetMatch.ambiguous)
        var catalogUnread = false
        // A folded pair is kept only while no unselected source object folds to the same name, which only the
        // whole source catalog can say; read it only when a pair needed the fold.
        if !targetObjects.allExact(targetMatch.matches) {
            let sourceObjects = try? await catalog.objects(in: sourceEndpoint, connection: connection, complete: true)
            catalogUnread = sourceObjects == nil
            targetMatch = targetObjects.matched(selections, rivals: sourceObjects)
        }
        let existingTargets = targetMatch.matches
        let ambiguousTargets = Set(targetMatch.ambiguous)
        var pending: [PendingDefinition] = []
        for selection in Self.orderedByKind(selections) {
            guard let read = definitionReads[selection.id] else {
                skipped.append(ObjectCopySkip(selection: selection, reason: Self.noDefinition))
                continue
            }
            let definition: String
            switch Self.definitionOutcome(read, sentAs: targetScriptText) {
            case .skipped(let reason):
                skipped.append(ObjectCopySkip(selection: selection, reason: reason))
                continue
            case .runnable(let runnable):
                definition = runnable
            }
            // A list that failed reads as empty, and a `CREATE OR REPLACE` taken as new would overwrite under Skip.
            if targetObjects.unlisted.contains(selection.kind) {
                skipped.append(ObjectCopySkip(selection: selection, reason: Self.targetUnlisted))
                continue
            }
            // A trigger on a view held back here would be installed on whichever object the fold could not settle.
            let onHeldView = selection.kind == .trigger && ambiguousTargets.contains { held in
                (held.kind == .view || held.kind == .materializedView) && CatalogName.same(held.name, selection.owner)
            }
            if ambiguousTargets.contains(selection) || onHeldView {
                let unverified = catalogUnread && !ambiguousInTarget.contains(selection)
                skipped.append(ObjectCopySkip(
                    selection: selection, reason: unverified ? Self.foldUnverified : Self.ambiguousInTarget
                ))
                continue
            }
            let existing = existingTargets[selection]
            // Add rows promises the target's structure is kept, and these objects hold no rows at
            // all, so replacing one would be pure destruction with nothing to gain by it.
            if existing != nil, request.existingPolicy != .replace {
                skipped.append(ObjectCopySkip(selection: selection, reason: Self.alreadyThere))
                continue
            }
            pending.append(PendingDefinition(selection: selection, definition: definition, read: read, target: existing))
        }
        return pending
    }

    // `recreated` holds each target object a built step drops and creates again.
    private func buildDefinitionSteps(
        _ request: ObjectCopyRequest,
        pending: [PendingDefinition],
        targetEndpoint: DatabaseEndpoint,
        droppedWithTable: Set<ObjectCopySelection> = [],
        skipped: inout [ObjectCopySkip]
    ) async throws -> (steps: [ObjectCopyDefinitionStep], recreated: Set<ObjectCopySelection>) {
        guard !pending.isEmpty else { return ([], []) }
        let targetSchema = targetEndpoint.schema
        let targetIndexedKinds = SourceObjectIndexes.carriedKinds(on: request.target.databaseType)
        let inputs = pending.map { item in
            ObjectCopyDefinitionInput(
                id: item.selection.id,
                identity: CompareObjectIdentity(
                    kind: item.selection.kind,
                    schema: targetSchema ?? item.selection.schema,
                    name: item.selection.name,
                    signature: item.selection.signature
                ),
                definition: item.definition,
                read: item.read,
                targetCarriesIndexes: targetIndexedKinds.contains(item.selection.kind),
                // Dropped as the kind the target actually holds. A source view over a target
                // materialized view emitted `DROP VIEW`, which those engines refuse.
                drop: item.target.flatMap { target in
                    droppedWithTable.contains(target) ? nil : CompareObjectResult(
                        identity: CompareObjectIdentity(
                            kind: target.kind,
                            schema: targetSchema ?? target.schema,
                            name: target.name,
                            // A trigger's owning table travels in the same slot a routine's
                            // argument list does, which is the shape `triggerReads` already uses,
                            // and is what lets PostgreSQL spell `DROP TRIGGER name ON table`.
                            signature: target.signature ?? target.owner
                        ),
                        status: .onlyInTarget
                    )
                }
            )
        }
        let built = try await manager.withMetadataDriver(
            scope: targetScope(request, endpoint: targetEndpoint)
        ) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                throw ObjectCopyError.refused(Self.noTargetDriver)
            }
            let builder = SourceObjectSyncBuilder(
                targetDriver: plugin,
                targetDatabaseType: driver.connection.type,
                indexSchema: plugin.currentSchema
            )
            var builds: [String: ObjectCopyDefinitionBuild] = [:]
            for input in inputs {
                builds[input.id] = try Self.definitionBuild(for: input, using: builder)
            }
            return builds
        }

        var steps: [ObjectCopyDefinitionStep] = []
        var recreated: Set<ObjectCopySelection> = []
        for item in pending {
            switch built[item.selection.id] {
            case .refused(let reason)?:
                skipped.append(ObjectCopySkip(selection: item.selection, reason: reason))
            case .built(let drop, let create, let note)? where !create.isEmpty:
                let settingsNote = item.read.creationScopeUnreadable ? Self.creationSettingsUnreadable : nil
                steps.append(ObjectCopyDefinitionStep(
                    selection: item.selection,
                    dropStatements: drop,
                    createStatements: create,
                    creationScope: item.read.creationScope,
                    note: [note, settingsNote].compactMap { $0 }.joined(separator: " ").nilIfEmpty
                ))
                if let target = item.target { recreated.insert(target) }
            case .built?, nil:
                skipped.append(ObjectCopySkip(selection: item.selection, reason: Self.noDefinition))
            }
        }
        return (steps, recreated)
    }

    private func sourceDefinitions(
        sourceEndpoint: DatabaseEndpoint,
        selections: [ObjectCopySelection],
        sourceReads: [TableStructureRead],
        connection: DatabaseConnection
    ) async throws -> [String: RoutineSourceRead] {
        let views = sourceReads.filter { read in
            selections.contains { selection in
                (selection.kind == .view || selection.kind == .materializedView)
                    && Self.foldsAlike(selection.name, read.table.name)
            }
        }
        // By bytes, so two owners whose names differ only in Unicode form are both read.
        var seenOwners: Set<CatalogName> = []
        let triggerTables = (selections.filter { $0.kind == .trigger }.compactMap(\.owner) + sourceReads.map(\.table.name))
            .filter { seenOwners.insert(CatalogName($0)).inserted }
        let schema = sourceEndpoint.schema
        let endpointName = sourceEndpoint.qualifiedDescription
        try await manager.ensureConnected(connection)
        return try await manager.withMetadataDriver(scope: sourceEndpoint.scope) { driver in
            guard let plugin = CompareMetadataService.pluginDriver(from: driver) else {
                return [:]
            }
            return try await Self.sourceDefinitionReads(
                for: selections,
                views: views,
                triggerTables: triggerTables,
                schema: schema,
                endpointName: endpointName,
                using: plugin
            )
        }
    }

    // MARK: - Helpers

    // A database that does not exist yet cannot be connected to, so planning for one asks the
    // server instead. The run switches to the real scope once `CREATE DATABASE` has succeeded.
    private func targetScope(
        _ request: ObjectCopyRequest,
        endpoint: DatabaseEndpoint
    ) -> DatabaseScope {
        guard request.destination.createsDatabase else { return endpoint.scope }
        return DatabaseScope(connectionId: endpoint.connectionId, database: "", schema: nil)
    }
}

extension ObjectCopyPlanner {
    // Exact spelling first, and a folded match only when it is one to one. PostgreSQL allows quoted `Orders` and
    // `orders` side by side, and folding first resolved both selections to whichever the driver listed first.
    private func matches(
        _ selections: [ObjectCopySelection],
        in reads: [TableStructureRead]
    ) -> [ObjectCopySelection: TableStructureRead] {
        let paired = Self.pairedByName(selections.filter { $0.kind.carriesRows }, reads, name: \.table.name)
        return Dictionary(paired, uniquingKeysWith: { first, _ in first })
    }
}

// Two source scopes can land in one target schema, and each matched its target tables alone: two schemas each with
// `orders`, copied into one, would both claim its `orders`, so Add rows mixed their rows and Replace dropped one
// copy for the other. Every claim on such a table is refused, as neither scope's is the one meant. One scope's two
// Unicode spellings of a name are refused the same way, since a collation can make one table of them.
extension ObjectCopyPlanner {
    private static func refuseSharedTargets(_ passes: inout [ScopePass]) {
        var claims: [(scope: Int, key: String, table: String)] = []
        var owners: [(pass: Int, draft: Int)] = []
        for (passIndex, pass) in passes.enumerated() {
            for (draftIndex, draft) in pass.drafts.enumerated() {
                claims.append((passIndex, targetClaimKey(
                    endpoint: pass.targetEndpoint.id, schema: draft.targetSchema, table: draft.targetTable
                ), draft.targetTable))
                owners.append((passIndex, draftIndex))
            }
        }
        let refused = sharedClaims(claims)
        guard !refused.isEmpty else { return }
        var dropped: [Int: Set<Int>] = [:]
        for index in refused {
            dropped[owners[index].pass, default: []].insert(owners[index].draft)
        }
        var refusedTables: [(namespace: String?, table: String)] = []
        for (passIndex, draftIndexes) in dropped {
            for draftIndex in draftIndexes.sorted() {
                let selection = passes[passIndex].drafts[draftIndex].selection
                refusedTables.append((passes[passIndex].sourceNamespace, selection.name))
                passes[passIndex].skipped.append(ObjectCopySkip(selection: selection, reason: sharedTarget))
            }
            passes[passIndex].drafts = passes[passIndex].drafts.enumerated()
                .filter { !draftIndexes.contains($0.offset) }
                .map(\.element)
        }
        dropTriggers(on: refusedTables, in: &passes, reason: sharedTarget)
    }

    // Every claim on a target object another pending definition also claims: from another scope, or a Unicode twin
    // within one scope, as `sharedClaims` decides for tables.
    private static func refuseSharedDefinitions(
        _ pending: inout [[PendingDefinition]], passes: [ScopePass], skipped: inout [ObjectCopySkip]
    ) {
        var claims: [(scope: Int, key: String, table: String)] = []
        var owners: [(pass: Int, item: Int)] = []
        for (passIndex, pass) in passes.enumerated() {
            for (itemIndex, item) in pending[passIndex].enumerated() {
                claims.append((passIndex, definitionClaimKey(
                    endpoint: pass.targetEndpoint.id,
                    schema: pass.targetEndpoint.schema ?? item.selection.schema,
                    selection: item.selection,
                    routinesShareOneNamespace: pass.targetObjects.routinesShareOneNamespace
                ), item.selection.name))
                owners.append((passIndex, itemIndex))
            }
        }
        let refused = sharedClaims(claims)
        guard !refused.isEmpty else { return }
        var dropped: [Int: Set<Int>] = [:]
        for index in refused {
            dropped[owners[index].pass, default: []].insert(owners[index].item)
        }
        for (passIndex, items) in dropped {
            // A trigger on a refused view would be put on the target view the copy left alone.
            let views = items.map { pending[passIndex][$0].selection }
                .filter { $0.kind == .view || $0.kind == .materializedView }
            var left = items
            for (offset, item) in pending[passIndex].enumerated() where item.selection.kind == .trigger {
                if views.contains(where: { CatalogName.same($0.name, item.selection.owner) }) { left.insert(offset) }
            }
            for offset in left.sorted() {
                skipped.append(ObjectCopySkip(
                    selection: pending[passIndex][offset].selection,
                    reason: items.contains(offset) ? sharedDefinitionTarget : onRefusedView
                ))
            }
            pending[passIndex] = pending[passIndex].enumerated().filter { !left.contains($0.offset) }.map(\.element)
        }
    }

    // Keyed by each replaced table's selection, for the review to say what its DROP takes with it.
    private static func triggerRemovalNotes(
        passes: [ScopePass], recreated: Set<ObjectCopySelection>
    ) -> [ObjectCopySelection: String] {
        var notes: [ObjectCopySelection: String] = [:]
        for pass in passes {
            for draft in pass.drafts where draft.dropsFirst {
                let removed = removedTriggers(
                    on: draft.targetTable, schema: draft.targetSchema, in: pass.targetObjects, recreated: recreated
                )
                notes[draft.selection] = triggerRemovalNote(
                    removing: removed, unlisted: pass.targetObjects.unlisted.contains(.trigger)
                )
            }
        }
        return notes
    }

    // A trigger on a refused table would be created on a table the copy never writes, and a folded owner could
    // pair it with, and so drop, a trigger on another table of the target. Across every pass, by the engine's own
    // namespace: MySQL lists a table with no schema and its trigger under the database's name, two passes.
    private static func dropTriggers(
        on tables: [(namespace: String?, table: String)], in passes: inout [ScopePass], reason: String
    ) {
        guard !tables.isEmpty else { return }
        for index in passes.indices {
            let namespace = passes[index].sourceNamespace
            let scope = passes[index].scope
            let orphaned = scope.objects.filter { object in
                guard object.kind == .trigger, let owner = object.owner else { return false }
                return tables.contains { CatalogName.same($0.namespace, namespace) && CatalogName.same($0.table, owner) }
            }
            guard !orphaned.isEmpty else { continue }
            passes[index].skipped += orphaned.map { ObjectCopySkip(selection: $0, reason: reason) }
            passes[index].scope = Scope(namespace: scope.namespace, objects: scope.objects.filter { !orphaned.contains($0) })
        }
    }
}
