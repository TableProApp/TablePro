//
//  ERDiagramViewModel+Editing.swift
//  TablePro
//

import AppKit
import Foundation
import TableProPluginKit

struct ERDiagramPendingPlacement: Equatable {
    let point: CGPoint
    var tableName: String?
}

struct ERDiagramColumnHit: Equatable {
    let nodeId: UUID
    let tableName: String
    let columnName: String
    let rowRect: CGRect
    let isDropped: Bool
    var canHoldKey = false
}

struct ERDiagramForeignKeyDraft: Equatable {
    struct ColumnPair: Identifiable, Equatable {
        let id: UUID
        var column: String
        var referencedColumn: String

        init(id: UUID = UUID(), column: String, referencedColumn: String) {
            self.id = id
            self.column = column
            self.referencedColumn = referencedColumn
        }
    }

    enum Issue: Equatable {
        case noPairs
        case incompletePair
        case repeatedColumn(String)
        case repeatedReferencedColumn(String)

        var message: String {
            switch self {
            case .noPairs, .incompletePair:
                String(localized: "Choose a column and a referenced column in every row.")
            case .repeatedColumn(let name), .repeatedReferencedColumn(let name):
                String(format: String(localized: "“%@” is used more than once."), name)
            }
        }
    }

    let table: String
    var pairs: [ColumnPair]
    var referencedTable: String
    var name: String
    var onDelete: EditableForeignKeyDefinition.ReferentialAction = .noAction
    var onUpdate: EditableForeignKeyDefinition.ReferentialAction = .noAction

    var issue: Issue? {
        guard !pairs.isEmpty else { return .noPairs }
        guard !pairs.contains(where: { $0.column.isEmpty || $0.referencedColumn.isEmpty }) else { return .incompletePair }
        if let repeated = Self.firstRepeated(pairs.map(\.column)) { return .repeatedColumn(repeated) }
        if let repeated = Self.firstRepeated(pairs.map(\.referencedColumn)) { return .repeatedReferencedColumn(repeated) }
        return nil
    }

    // Pair order is key order on both sides, which is what the database matches the referenced key by.
    var foreignKey: EditableForeignKeyDefinition {
        var foreignKey = EditableForeignKeyDefinition.placeholder()
        foreignKey.name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        foreignKey.columns = pairs.map(\.column)
        foreignKey.referencedTable = referencedTable
        foreignKey.referencedColumns = pairs.map(\.referencedColumn)
        foreignKey.onDelete = onDelete
        foreignKey.onUpdate = onUpdate
        return foreignKey
    }

    // A drop on a member of a composite key offers the whole key, with the dragged pair at that member's position.
    static func starting(
        table: String,
        column: String,
        referencedTable: String,
        keyColumns: [String],
        target: String?,
        sourceColumns: [String],
        name: String
    ) -> ERDiagramForeignKeyDraft {
        let pairs: [ColumnPair]
        if let target, !keyColumns.contains(target) {
            pairs = [ColumnPair(column: column, referencedColumn: target)]
        } else if keyColumns.isEmpty {
            pairs = [ColumnPair(column: column, referencedColumn: target ?? "")]
        } else {
            let position = target.flatMap { keyColumns.firstIndex(of: $0) }
            pairs = guessedPairs(for: keyColumns, keeping: column, at: position, from: sourceColumns)
        }
        return ERDiagramForeignKeyDraft(table: table, pairs: pairs, referencedTable: referencedTable, name: name)
    }

    func settingColumn(_ column: String, of id: UUID) -> ERDiagramForeignKeyDraft {
        var draft = self
        guard let index = draft.pairs.firstIndex(where: { $0.id == id }) else { return self }
        draft.pairs[index].column = column
        return draft
    }

    func settingReferencedColumn(_ column: String, of id: UUID) -> ERDiagramForeignKeyDraft {
        var draft = self
        guard let index = draft.pairs.firstIndex(where: { $0.id == id }) else { return self }
        draft.pairs[index].referencedColumn = column
        return draft
    }

    func addingPair() -> ERDiagramForeignKeyDraft {
        var draft = self
        draft.pairs.append(ColumnPair(column: "", referencedColumn: ""))
        return draft
    }

    // The last pair stays: a key needs at least one.
    func removingPairs(_ ids: Set<UUID>) -> ERDiagramForeignKeyDraft {
        let kept = pairs.filter { !ids.contains($0.id) }
        guard !kept.isEmpty else { return self }
        var draft = self
        draft.pairs = kept
        return draft
    }

    func movingPairs(fromOffsets source: IndexSet, toOffset destination: Int) -> ERDiagramForeignKeyDraft {
        let moving = source.filter { pairs.indices.contains($0) }.map { pairs[$0] }
        var remaining = pairs.enumerated().filter { !source.contains($0.offset) }.map(\.element)
        let insertion = destination - source.filter { $0 < destination }.count
        remaining.insert(contentsOf: moving, at: min(max(insertion, 0), remaining.count))
        var draft = self
        draft.pairs = remaining
        return draft
    }

    // The referenced side follows the referenced table's key, so both change in one write.
    func referencing(_ table: String, keyColumns: [String], sourceColumns: [String]) -> ERDiagramForeignKeyDraft {
        var draft = self
        draft.referencedTable = table
        let first = pairs.first?.column ?? ""
        draft.pairs = keyColumns.isEmpty
            ? [ColumnPair(column: first, referencedColumn: "")]
            : Self.guessedPairs(for: keyColumns, keeping: first, at: nil, from: sourceColumns)
        return draft
    }

    // Unplaced, the kept column takes a key column no other column is named after, else the last: a table's own id shares the referenced id's name.
    private static func guessedPairs(
        for keyColumns: [String],
        keeping column: String,
        at position: Int?,
        from sourceColumns: [String]
    ) -> [ColumnPair] {
        let others = sourceColumns.filter { $0 != column }
        func namesake(of key: String, excluding used: Set<String>) -> String? {
            others.first { !used.contains($0) && $0.caseInsensitiveCompare(key) == .orderedSame }
        }
        let slot = position
            ?? keyColumns.firstIndex { namesake(of: $0, excluding: []) == nil }
            ?? max(keyColumns.count - 1, 0)
        var used: Set<String> = []
        return keyColumns.enumerated().map { offset, key in
            guard offset != slot else { return ColumnPair(column: column, referencedColumn: key) }
            let match = namesake(of: key, excluding: used) ?? ""
            if !match.isEmpty { used.insert(match) }
            return ColumnPair(column: match, referencedColumn: key)
        }
    }

    private static func firstRepeated(_ names: [String]) -> String? {
        var seen = Set<String>()
        return names.first { !seen.insert($0).inserted }
    }
}

extension ERDiagramViewModel {
    var edits: ERDiagramSchemaEdits? {
        if let existing = editsIfCreated { return existing }
        guard let connection = editingConnection else { return nil }
        let created = ERDiagramSchemaEdits(
            connection: connection,
            databaseName: scope?.database ?? databaseName,
            schemaName: scope?.schema ?? schemaName,
            provider: services.databaseManager,
            objectKind: { [weak self] table in self?.kind(of: table) ?? .table }
        )
        created.onChange = { [weak self] in self?.refreshStagedOverlay() }
        created.onAppliedOutsideSave = { [weak self] in
            Task { await self?.refresh() }
        }
        adoptEdits(created)
        return created
    }

    func kind(of table: String) -> TableInfo.TableType {
        objectKinds[CatalogName(table)] ?? .table
    }

    // Nothing is offered while a save runs, the way the Structure tab locks its grid.
    func allows(_ operation: StructureEditOperation, on table: String) -> Bool {
        guard let connection = editingConnection, editsIfCreated?.isSaving != true else { return false }
        return StructureEditGate(databaseType: connection.type, objectKind: kind(of: table)).allows(operation)
    }

    var canLinkColumns: Bool {
        guard loadState == .loaded, let connection = editingConnection, editsIfCreated?.isSaving != true else {
            return false
        }
        return StructureEditGate(databaseType: connection.type, objectKind: .table).allows(.addForeignKey)
    }

    private var canCreateTable: Bool {
        guard let coordinator, !coordinator.safeModeLevel.blocksAllWrites else { return false }
        return CreateTableEligibility.canCreateTable(with: services.databaseManager.driver(for: connectionId))
    }

    // MARK: - Hit Testing

    func node(withId id: UUID) -> ERTableNode? {
        graph.nodes.first { $0.id == id }
    }

    func edge(withId id: UUID) -> EREdge? {
        graph.edges.first { $0.id == id }
    }

    func columnHit(at point: CGPoint) -> ERDiagramColumnHit? {
        guard let nodeId = nodeId(at: point),
              let rect = cachedNodeRects[nodeId],
              let node = node(withId: nodeId)
        else { return nil }
        let offset = point.y - rect.minY - ERDiagramLayout.headerHeight
        guard offset >= 0 else { return nil }
        let index = Int(offset / ERDiagramLayout.columnRowHeight)
        guard node.displayColumns.indices.contains(index) else { return nil }
        let column = node.displayColumns[index]
        return ERDiagramColumnHit(
            nodeId: nodeId,
            tableName: node.tableName,
            columnName: column.name,
            rowRect: ERDiagramLayout.rowRect(at: index, in: rect),
            isDropped: column.stagedEdit == .dropped,
            canHoldKey: column.stagedEdit != .dropped && allows(.addForeignKey, on: node.tableName)
        )
    }

    func selectNode(_ id: UUID?) {
        selectedEdgeId = nil
        selectedNodeId = id
        if let inspectedTable, node(withId: id ?? UUID())?.tableName != inspectedTable {
            stopInspecting()
        }
    }

    func selectEdge(_ id: UUID?) {
        selectedNodeId = nil
        selectedEdgeId = id
        stopInspecting()
    }

    // MARK: - Inspector (SC-15)

    // The table whose staged row the inspector edits with the Structure editor's form.
    var inspectedSession: StructureEditingSession? {
        inspectedTable.flatMap { editsIfCreated?.session(named: $0) }
    }

    private func stopInspecting() {
        inspectedSession?.editor.clearSelection()
        inspectedTable = nil
    }

    private func inspect(_ table: String, _ body: @escaping @MainActor (ERDiagramSchemaEdits) async throws -> StructureEditingSession?) {
        stage { [weak self] edits in
            guard let session = try await body(edits), let self else { return }
            if let id = graph.nodeId(of: table) {
                selectedEdgeId = nil
                selectedNodeId = id
            }
            inspectedTable = session.tableName
            coordinator?.trailingPaneProxy?.showInspector()
        }
    }

    func addColumn(to table: String) {
        inspect(table) { try await $0.stageNewColumn(in: table) }
    }

    func editColumn(_ column: String, in table: String) {
        inspect(table) { try await $0.revealColumn(column, in: table) }
    }

    // MARK: - Menus

    func menuSections(for target: ERDiagramMenuTarget) -> [[ERDiagramMenuEntry]] {
        switch target {
        case .table(let table):
            return tableSections(table)
        case .column(let table, let column):
            let isDropped = isColumnDropped(column, in: table)
            var editItems: [ERDiagramMenuEntry] = []
            if allows(.addForeignKey, on: table), !isDropped {
                editItems.append(ERDiagramMenuEntry(
                    String(localized: "Add Foreign Key…"), .addForeignKey(table: table, column: column)
                ))
            }
            if allows(.renameColumn, on: table), !isDropped {
                editItems.append(ERDiagramMenuEntry(
                    String(localized: "Rename Column…"), .renameColumn(table: table, column: column)
                ))
            }
            // Destructive items go last, behind a separator, the way macOS sets them apart.
            var dropItems = graph.edges
                .filter { CatalogName.same($0.fromTable, table) && $0.fromColumns.contains(column) && canDrop($0) }
                .map {
                    ERDiagramMenuEntry(
                        String(format: String(localized: "Delete Foreign Key %@"), $0.fkName),
                        .dropForeignKey($0.id)
                    )
                }
            if allows(.dropColumn, on: table), !isDropped {
                dropItems.append(ERDiagramMenuEntry(
                    String(localized: "Delete Column"), .dropColumn(table: table, column: column)
                ))
            }
            return [editItems, addColumnItems(table), openItems(table), dropItems]
        case .edge(let id):
            guard let edge = edge(withId: id) else { return [] }
            if edge.cardinality == .manyToMany {
                return [openItems(edge.fkName)]
            }
            let structure = ERDiagramMenuEntry(
                String(format: String(localized: "Show Structure of %@"), edge.fromTable),
                .showStructure(edge.fromTable)
            )
            let dropItems = canDrop(edge)
                ? [ERDiagramMenuEntry(String(localized: "Delete Foreign Key"), .dropForeignKey(id))]
                : []
            return [[structure], dropItems]
        case .canvas(let point):
            let createItems = canCreateTable
                ? [ERDiagramMenuEntry(String(localized: "New Table…"), .newTable(at: point))]
                : []
            return [createItems, [ERDiagramMenuEntry(String(localized: "Refresh"), .refresh)]]
        }
    }

    // For the diagram's options menu, so the selected table or key needs no right-click.
    var selectionMenuSections: [[ERDiagramMenuEntry]] {
        if let edgeId = selectedEdgeId {
            return menuSections(for: .edge(edgeId))
        }
        let tables = selectedTableNames
        guard tables.count == 1, let table = tables.first else { return [] }
        return menuSections(for: .table(table))
    }

    private func tableSections(_ table: String) -> [[ERDiagramMenuEntry]] {
        [
            openItems(table),
            addColumnItems(table),
            [ERDiagramMenuEntry(String(localized: "Copy Name"), .copyName(table))]
        ]
    }

    private func openItems(_ table: String) -> [ERDiagramMenuEntry] {
        [
            ERDiagramMenuEntry(String(localized: "Open Table"), .openTable(table)),
            ERDiagramMenuEntry(String(localized: "Show Structure"), .showStructure(table))
        ]
    }

    private func addColumnItems(_ table: String) -> [ERDiagramMenuEntry] {
        allows(.addColumn, on: table) ? [ERDiagramMenuEntry(String(localized: "Add Column…"), .addColumn(table: table))] : []
    }

    private func isColumnDropped(_ column: String, in table: String) -> Bool {
        guard let id = graph.nodeId(of: table), let node = node(withId: id) else { return false }
        return node.columns.first { $0.name == column }?.stagedEdit == .dropped
    }

    private func canDrop(_ edge: EREdge) -> Bool {
        edge.cardinality != .manyToMany && edge.stagedEdit != .dropped && allows(.dropForeignKey, on: edge.fromTable)
    }

    func perform(_ command: ERDiagramMenuCommand) {
        switch command {
        case .openTable(let table):
            openTable(table)
        case .showStructure(let table):
            open(table, showStructure: true)
        case .copyName(let table):
            ClipboardService.shared.writeText(table)
        case .addColumn(let table):
            addColumn(to: table)
        case .renameColumn(let table, let column):
            editColumn(column, in: table)
        case .dropColumn(let table, let column):
            stage { try await $0.dropColumn(column, on: table) }
        case .addForeignKey(let table, let column):
            beginForeignKey(from: table, column: column, to: nil)
        case .dropForeignKey(let id):
            dropForeignKey(id)
        case .newTable(let point):
            requestNewTable(at: point)
        case .refresh:
            Task { await refresh() }
        }
    }

    func openTable(_ table: String) {
        open(table, showStructure: false)
    }

    // A view opens as a view, so its tab offers what the view allows and shows its own DDL.
    private func open(_ table: String, showStructure: Bool) {
        let kind = kind(of: table)
        coordinator?.openTableTab(
            table,
            schema: scope?.schema ?? schemaName,
            database: scope?.database ?? databaseName,
            showStructure: showStructure,
            isView: !kind.allowsRowEditing,
            objectType: kind,
            forceNonPreview: true
        )
    }

    private func requestNewTable(at point: CGPoint) {
        guard let coordinator else { return }
        pendingPlacement = ERDiagramPendingPlacement(point: point)
        coordinator.createNewTable(databaseName: scope?.database ?? databaseName, schemaName: scope?.schema ?? schemaName)
    }

    // MARK: - Foreign Keys

    var canDeleteSelection: Bool {
        guard let id = selectedEdgeId, let edge = edge(withId: id) else { return false }
        return canDrop(edge)
    }

    @discardableResult
    func deleteSelection() -> Bool {
        guard canDeleteSelection, let id = selectedEdgeId else { return false }
        dropForeignKey(id)
        return true
    }

    private func dropForeignKey(_ id: UUID) {
        guard let edge = edge(withId: id), canDrop(edge) else { return }
        let tables = savedGraph.nodes.map(\.tableName)
        stage {
            try await $0.dropForeignKey(
                named: edge.fkName,
                columns: edge.fromColumns,
                referencing: edge.toTable,
                on: edge.fromTable,
                tables: tables
            )
        }
    }

    func canLink(from source: ERDiagramColumnHit, to target: ERDiagramColumnHit) -> Bool {
        source.canHoldKey && !target.isDropped && kind(of: target.tableName).isForeignKeyTarget
            && !(source.tableName == target.tableName && source.columnName == target.columnName)
    }

    // Staged at once and selected, so its References, columns and actions are set in the inspector.
    func beginForeignKey(from table: String, column: String, to target: ERDiagramColumnHit?) {
        let foreignKey = foreignKeyDraft(from: table, column: column, to: target).foreignKey
        inspect(table) { try await $0.stageNewForeignKey(foreignKey, in: table) }
    }

    // From the menu the key starts at "Choose a Table"; a drag names the table it was dropped on.
    func foreignKeyDraft(from table: String, column: String, to target: ERDiagramColumnHit?) -> ERDiagramForeignKeyDraft {
        let referencedTable = target?.tableName ?? ""
        return .starting(
            table: table,
            column: column,
            referencedTable: referencedTable,
            keyColumns: referencedTable.isEmpty ? [] : referencedKeyColumns(in: referencedTable),
            target: target?.columnName,
            sourceColumns: columnNames(of: table),
            name: defaultForeignKeyName(table: table, column: column)
        )
    }

    var referenceableTables: [String] {
        stagedFullGraph.nodes.map(\.tableName).filter { kind(of: $0).isForeignKeyTarget }.sorted()
    }

    func columnNames(of table: String) -> [String] {
        guard let id = stagedFullGraph.nodeId(of: table),
              let node = stagedFullGraph.nodes.first(where: { $0.id == id })
        else { return [] }
        return node.columns.filter { $0.stagedEdit != .dropped }.map(\.name)
    }

    // In table order, which is the key's own order unless it was declared in another; the reader can reorder the pairs.
    func referencedKeyColumns(in table: String) -> [String] {
        guard let id = stagedFullGraph.nodeId(of: table),
              let node = stagedFullGraph.nodes.first(where: { $0.id == id })
        else { return [] }
        let kept = node.columns.filter { $0.stagedEdit != .dropped }
        let keys = kept.filter(\.isPrimaryKey).map(\.name)
        return keys.isEmpty ? kept.prefix(1).map(\.name) : keys
    }

    // MySQL wants a foreign key's name unique in the whole database, so it is checked against every key
    // read, drawn or not.
    func defaultForeignKeyName(table: String, column: String) -> String {
        let taken = takenForeignKeyNames
        let base = String("fk_\(table)_\(column)".prefix(Self.identifierLimit))
        guard taken.contains(base) else { return base }
        for suffix in 2...999 {
            let tail = "_\(suffix)"
            let candidate = String(base.prefix(Self.identifierLimit - tail.count)) + tail
            if !taken.contains(candidate) { return candidate }
        }
        return base
    }

    // A key staged for dropping gives its name back, so it can be replaced in the same save.
    func isForeignKeyNameTaken(_ name: String) -> Bool {
        takenForeignKeyNames.contains(name)
    }

    private var takenForeignKeyNames: Set<String> {
        Set(stagedFullGraph.edges.filter { $0.stagedEdit != .dropped }.map(\.fkName))
            .union(savedGraph.undrawnForeignKeyNames.values.joined())
    }

    private static let identifierLimit = 63

    private var stagedFullGraph: ERDiagramGraph {
        ERDiagramStagedOverlay.apply(edits?.tableEdits() ?? [:], to: savedGraph)
    }

    // MARK: - Columns

    private func stage(_ body: @escaping @MainActor (ERDiagramSchemaEdits) async throws -> Void) {
        guard let edits else { return }
        let id = UUID()
        let task = Task { @MainActor [weak self] in
            defer { self?.finishStaging(id) }
            do {
                try await body(edits)
            } catch {
                AlertHelper.showError(
                    error,
                    title: String(localized: "Couldn't Stage the Change"),
                    window: self?.coordinator?.contentWindow
                )
            }
        }
        track(task, id: id)
    }

    // MARK: - Save, Preview, Undo

    func applyStagedEdits(coordinator: MainContentCoordinator?) async -> StructureSaveOutcome {
        await awaitPendingStaging()
        guard let edits = editsIfCreated, edits.hasChanges else { return .nothingToApply }
        beginSavingEdits()
        defer { endSavingEdits() }
        let result = await edits.apply(coordinator: coordinator)
        if !result.appliedTables.isEmpty {
            await refresh()
        }
        // Work staged while the reload ran is still unsaved, so a close must not go ahead over it.
        if result.outcome == .applied, holdsUnsavedWork {
            return .refused
        }
        return result.outcome
    }

    func previewStagedEdits(coordinator: MainContentCoordinator) async {
        await awaitPendingStaging()
        guard let edits = editsIfCreated, edits.hasChanges else { return }
        let review = await edits.reviewStatements()
        guard coordinator.activeSheet == nil else { return }
        coordinator.presentChangeReview(review.statements, warning: review.warning, failure: review.failure)
    }

    func discardStagedEdits() {
        editsIfCreated?.discardAll()
    }

    var canUndoStagedEdit: Bool { editsIfCreated?.canUndo ?? false }
    var canRedoStagedEdit: Bool { editsIfCreated?.canRedo ?? false }

    func undoStagedEdit() {
        editsIfCreated?.undo()
    }

    func redoStagedEdit() {
        editsIfCreated?.redo()
    }
}
