//
//  ERDiagramSchemaEdits.swift
//  TablePro
//

import Combine
import Foundation

enum ERDiagramEditError: LocalizedError, Equatable {
    case columnNotFound(table: String, column: String)
    case foreignKeyNotFound(table: String, name: String)
    case saveInProgress
    case referencedByStagedKey(table: String, column: String)
    case missingUnderStagedKey(table: String, column: String)

    var errorDescription: String? {
        switch self {
        case .missingUnderStagedKey(let table, let column):
            String(
                format: String(
                    localized: "A foreign key staged in this diagram uses “%1$@.%2$@”, which that table no longer has. Change the key or undo the change to the column."
                ),
                table,
                column
            )
        case .referencedByStagedKey(let table, let column):
            String(
                format: String(localized: "A foreign key staged in this diagram uses “%1$@.%2$@”. Save or undo that key before renaming the column."),
                table,
                column
            )
        case .saveInProgress:
            String(localized: "The diagram is saving its changes. Make this change once the save has finished.")
        case .columnNotFound(let table, let column):
            String(format: String(localized: "The column “%1$@” is no longer in “%2$@”."), column, table)
        case .foreignKeyNotFound(let table, let name):
            String(format: String(localized: "The foreign key “%1$@” is no longer on “%2$@”."), name, table)
        }
    }
}

// Each edited table stages on a Structure tab session of its own, so Review Changes and Save run the
// Structure tab's statement generator, Safe Mode check, confirmation and SQLite rebuild review.
@MainActor
final class ERDiagramSchemaEdits {
    let connection: DatabaseConnection
    let databaseName: String
    let schemaName: String?
    private let provider: any ScopedMetadataProviding
    private let executionGate: any ExecutionGate
    private let objectKind: @MainActor (String) -> TableInfo.TableType

    // Keyed by name bytes: a schema can hold two tables whose names Swift's String equates.
    private(set) var sessions: [CatalogName: StructureEditingSession] = [:]
    private(set) var tableOrder: [CatalogName] = []
    private var undoTables: [CatalogName] = []
    private var redoTables: [CatalogName] = []
    private var loading: [CatalogName: Task<StructureEditingSession, any Error>] = [:]
    private var appliedSubscriptions: [CatalogName: AnyCancellable] = [:]
    private var editSubscriptions: [CatalogName: AnyCancellable] = [:]
    private var changeSubscriptions: [CatalogName: AnyCancellable] = [:]
    // Set while a command here stages, which records its own edit once the change has landed.
    private var isStagingCommand = false
    private var isApplyingQueue = false
    private var generation = 0

    var onChange: (() -> Void)?
    // A SQLite rebuild runs from its review sheet after Save has returned.
    var onAppliedOutsideSave: (() -> Void)?

    init(
        connection: DatabaseConnection,
        databaseName: String,
        schemaName: String?,
        provider: any ScopedMetadataProviding,
        executionGate: any ExecutionGate = ExecutionGateProvider.shared,
        objectKind: @escaping @MainActor (String) -> TableInfo.TableType = { _ in .table }
    ) {
        self.connection = connection
        self.databaseName = databaseName
        self.schemaName = schemaName
        self.provider = provider
        self.executionGate = executionGate
        self.objectKind = objectKind
    }

    var hasChanges: Bool {
        sessions.values.contains { $0.changeManager.hasChanges }
    }

    // The diagram's staged edits counted the way the Structure view counts one table's.
    var changeSummary: PendingChangeSummary {
        sessions.values.reduce(into: PendingChangeSummary()) { summary, session in
            let table = session.changeManager.changeSummary
            summary.added += table.added
            summary.edited += table.edited
            summary.deleted += table.deleted
        }
    }

    var isSaving: Bool {
        isApplyingQueue || sessions.values.contains { $0.isApplying || $0.changeManager.isHeldForSave }
    }

    var editedTables: [String] {
        editedNames.map(\.text)
    }

    private var editedNames: [CatalogName] {
        tableOrder.filter { sessions[$0]?.changeManager.hasChanges == true }
    }

    // A key added here may name a column another table only gains in this save, so that table goes
    // first; a key dropped here may hold a column another table drops or changes, so this one goes
    // first. Only the referenced columns count, and a cycle keeps the order the edits were made in.
    var saveOrder: [String] {
        orderedForSave.map(\.text)
    }

    private var orderedForSave: [CatalogName] {
        let tables = editedNames
        var prerequisites: [CatalogName: Set<CatalogName>] = [:]
        for table in tables {
            guard let changes = sessions[table]?.changeManager.pendingChanges.values else { continue }
            for change in changes {
                switch change {
                case .addForeignKey(let key), .modifyForeignKey(_, let key):
                    let referenced = CatalogName(key.referencedTable)
                    guard referenced != table, tables.contains(referenced),
                          !gainedColumns(of: referenced).isDisjoint(with: key.referencedColumns)
                    else { continue }
                    prerequisites[table, default: []].insert(referenced)
                case .deleteForeignKey(let key):
                    let referenced = CatalogName(key.referencedTable)
                    guard referenced != table, tables.contains(referenced),
                          !changedColumns(of: referenced).isDisjoint(with: key.referencedColumns)
                    else { continue }
                    prerequisites[referenced, default: []].insert(table)
                default:
                    continue
                }
            }
        }
        var ordered: [CatalogName] = []
        var remaining = tables
        while !remaining.isEmpty {
            let placed = Set(ordered)
            let next = remaining.first { (prerequisites[$0] ?? []).isSubset(of: placed) } ?? remaining[0]
            ordered.append(next)
            remaining.removeAll { $0 == next }
        }
        return ordered
    }

    var canUndo: Bool {
        guard !isSaving, let table = undoTables.last else { return false }
        return sessions[table]?.changeManager.canUndo ?? false
    }

    var canRedo: Bool {
        guard !isSaving, let table = redoTables.last else { return false }
        return sessions[table]?.changeManager.canRedo ?? false
    }

    private func gainedColumns(of table: CatalogName) -> Set<String> {
        guard let changes = sessions[table]?.changeManager.pendingChanges.values else { return [] }
        return Set(changes.compactMap { change -> String? in
            switch change {
            case .addColumn(let column): column.name
            case .modifyColumn(let old, let new) where old.name != new.name: new.name
            default: nil
            }
        })
    }

    private func changedColumns(of table: CatalogName) -> Set<String> {
        guard let changes = sessions[table]?.changeManager.pendingChanges.values else { return [] }
        return Set(changes.compactMap { change -> String? in
            switch change {
            case .deleteColumn(let column): column.name
            case .modifyColumn(let old, _): old.name
            default: nil
            }
        })
    }

    func tableEdits() -> [CatalogName: ERDiagramStagedOverlay.TableEdits] {
        sessions.reduce(into: [:]) { result, entry in
            guard entry.value.changeManager.hasChanges else { return }
            result[entry.key] = ERDiagramStagedOverlay.TableEdits(entry.value.changeManager)
        }
    }

    func workingColumns(of table: String) -> [EditableColumnDefinition]? {
        sessions[CatalogName(table)]?.changeManager.workingColumns
    }

    // MARK: - Sessions

    func session(for table: String) async throws -> StructureEditingSession {
        let name = CatalogName(table)
        if let existing = sessions[name] { return existing }
        if let inFlight = loading[name] {
            let loaded = try await inFlight.value
            return sessions[name] ?? loaded
        }
        let session = StructureEditingSession(
            identity: "er-diagram.\(databaseName).\(schemaName ?? "").\(table)",
            connection: connection,
            databaseName: databaseName,
            schemaName: schemaName,
            tableName: table,
            objectKind: objectKind(table)
        )
        session.executionGate = executionGate
        let provider = provider
        let task = Task { @MainActor in
            try await session.loadEditingBaseline(provider: provider)
            return session
        }
        loading[name] = task
        defer { loading[name] = nil }
        let loaded = try await task.value
        adopt(loaded, for: name)
        return sessions[name] ?? loaded
    }

    private func adopt(_ session: StructureEditingSession, for table: CatalogName) {
        guard sessions[table] == nil else { return }
        sessions[table] = session
        // Every undo step, from the menu or typed in the inspector, puts its table in the save and undo order.
        editSubscriptions[table] = session.changeManager.$undoStepCount
            .dropFirst()
            .sink { [weak self] _ in
                guard let self, !isStagingCommand else { return }
                recordEdit(on: table.text)
            }
        // A keystroke in the inspector changes the staged row the canvas draws, inside one undo step.
        changeSubscriptions[table] = session.changeManager.$pendingChanges
            .dropFirst()
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.onChange?() }
        appliedSubscriptions[table] = session.$appliedVersion
            .dropFirst()
            .sink { [weak self] _ in
                Task { @MainActor in self?.sessionAppliedOutsideSave(table) }
            }
    }

    private func sessionAppliedOutsideSave(_ table: CatalogName) {
        guard !isApplyingQueue, sessions[table]?.changeManager.hasChanges == false else { return }
        forget(table)
        onChange?()
        onAppliedOutsideSave?()
    }

    private func forget(_ table: CatalogName) {
        sessions.removeValue(forKey: table)?.releaseViewWiring()
        appliedSubscriptions.removeValue(forKey: table)
        editSubscriptions.removeValue(forKey: table)
        changeSubscriptions.removeValue(forKey: table)
        tableOrder.removeAll { $0 == table }
        undoTables.removeAll { $0 == table }
        redoTables.removeAll { $0 == table }
    }

    // A session nothing is staged on holds a baseline that goes stale, so a refresh lets it go.
    func forgetUnedited() {
        for (table, session) in sessions where !session.changeManager.hasChanges && !session.isApplying {
            forget(table)
        }
    }

    // A command's change, recorded after it landed so the bar and the canvas count it at once.
    private func stage(on table: String, _ change: () throws -> Void) rethrows {
        isStagingCommand = true
        defer { isStagingCommand = false }
        try change()
        recordEdit(on: table)
    }

    private func recordEdit(on tableName: String) {
        let table = CatalogName(tableName)
        if !tableOrder.contains(table) {
            tableOrder.append(table)
        }
        undoTables.append(table)
        redoTables.removeAll()
        onChange?()
    }

    // MARK: - Staging

    // A save visits the tables it found when it started, so nothing is staged until it has ended:
    // an edit accepted mid-save would be left out of the save that then reports itself complete.
    private func stagingManager(for table: String) async throws -> StructureChangeManager? {
        guard !isSaving else { throw ERDiagramEditError.saveInProgress }
        let started = generation
        let manager = try await session(for: table).changeManager
        guard !isSaving else { throw ERDiagramEditError.saveInProgress }
        // A Discard while the baseline loaded covers this edit too: it was confirmed before the Discard.
        guard generation == started else { return nil }
        return manager
    }

    func addForeignKey(_ foreignKey: EditableForeignKeyDefinition, to table: String) async throws {
        guard let manager = try await stagingManager(for: table) else { return }
        stage(on: table) { manager.addForeignKey(foreignKey) }
    }

    // A key name is unique per table on every engine but DuckDB, which can give one name to keys into
    // two tables, so the referenced table is matched too. The columns are matched against the baseline
    // the first edit reads afresh, so a key replaced elsewhere since the diagram loaded is never dropped
    // in its place. The working copy keeps the driver's spelling, which SQLite takes from the REFERENCES
    // clause, and its columns' names from before a staged rename; the edge has the catalog's and the new.
    func dropForeignKey(
        named name: String,
        columns: [String],
        referencing referencedTable: String,
        on table: String,
        tables: [String]
    ) async throws {
        guard let manager = try await stagingManager(for: table) else { return }
        var renamed: [String: String] = [:]
        for case .modifyColumn(let old, let new) in manager.pendingChanges.values where old.name != new.name {
            renamed[old.name] = new.name
        }
        let tableSpellings = ForeignKeyCatalogNames.Lookup(tables)
        let columnSpellings = ForeignKeyCatalogNames.Lookup(manager.workingColumns.map(\.name) + renamed.keys)
        // A key staged here already names its columns as they will be.
        func drawn(_ column: String, isAdded: Bool) -> String {
            let spelled = columnSpellings.canonical(column) ?? column
            return isAdded ? spelled : renamed[spelled] ?? spelled
        }
        // A key already staged for dropping keeps its row, and its replacement may share its name.
        guard let foreignKey = manager.workingForeignKeys.first(where: { key in
            let change = manager.pendingChanges[.foreignKey(key.id)]
            if case .deleteForeignKey = change { return false }
            let isAdded = if case .addForeignKey = change { true } else { false }
            return key.name == name
                && CatalogName.same(tableSpellings.canonical(key.referencedTable) ?? key.referencedTable, referencedTable)
                && key.columns.count == columns.count
                && zip(key.columns, columns).allSatisfy { CatalogName.same(drawn($0, isAdded: isAdded), $1) }
        }) else {
            throw ERDiagramEditError.foreignKeyNotFound(table: table, name: name)
        }
        stage(on: table) { manager.deleteForeignKey(id: foreignKey.id) }
    }

    private func isReferencedByStagedKey(table: String, column: String) -> Bool {
        sessions.contains { owner, session in
            session.changeManager.pendingChanges.values.contains { change in
                switch change {
                case .addForeignKey(let key), .modifyForeignKey(_, let key):
                    (CatalogName.same(key.referencedTable, table) && key.referencedColumns.contains(column))
                        || (owner == CatalogName(table) && key.columns.contains(column))
                default:
                    false
                }
            }
        }
    }

    func addColumn(_ column: EditableColumnDefinition, to table: String) async throws {
        guard let manager = try await stagingManager(for: table) else { return }
        stage(on: table) { manager.addColumn(column) }
    }

    func renameColumn(_ name: String, to newName: String, on table: String) async throws {
        guard let manager = try await stagingManager(for: table) else { return }
        guard name != newName else { return }
        // The staged key would still name the old column, and its table saves after this one.
        if isReferencedByStagedKey(table: table, column: name) {
            throw ERDiagramEditError.referencedByStagedKey(table: table, column: name)
        }
        guard var column = manager.workingColumns.first(where: { $0.name == name }) else {
            throw ERDiagramEditError.columnNotFound(table: table, column: name)
        }
        column.name = newName
        stage(on: table) { manager.updateColumn(id: column.id, with: column) }
    }

    func dropColumn(_ name: String, on table: String) async throws {
        guard let manager = try await stagingManager(for: table) else { return }
        guard let column = manager.workingColumns.first(where: { $0.name == name }) else {
            throw ERDiagramEditError.columnNotFound(table: table, column: name)
        }
        if case .deleteColumn = manager.pendingChanges[.column(column.id)] { return }
        stage(on: table) { manager.deleteColumn(id: column.id) }
    }

    // Each column a staged key names must still be in its table as staged: a rename or drop made in the inspector,
    // of a loaded or a new column, reaches the manager without the diagram's own check.
    func columnMissingUnderStagedKey() -> ERDiagramEditError? {
        for (owner, session) in sessions.sorted(by: { $0.key < $1.key }) {
            for change in session.changeManager.pendingChanges.values {
                let key: EditableForeignKeyDefinition
                switch change {
                case .addForeignKey(let staged), .modifyForeignKey(_, let staged): key = staged
                default: continue
                }
                if let missing = missingColumn(of: key, owner: owner) { return missing }
            }
        }
        return nil
    }

    private func missingColumn(of key: EditableForeignKeyDefinition, owner: CatalogName) -> ERDiagramEditError? {
        let uses = key.columns.map { (owner, $0) }
            + key.referencedColumns.map { (CatalogName(key.referencedTable), $0) }
        for (table, column) in uses where !column.isEmpty && !table.text.isEmpty {
            guard let columns = sessions[table]?.changeManager.workingColumns else { continue }
            if !columns.contains(where: { $0.name == column }) {
                return .missingUnderStagedKey(table: table.text, column: column)
            }
        }
        return nil
    }

    // MARK: - Inspector

    // SC-15: a new column is a staged row of its table's Structure editor, selected there so the inspector edits it.
    func stageNewColumn(in table: String) async throws -> StructureEditingSession? {
        guard let manager = try await stagingManager(for: table), let session = sessions[CatalogName(table)] else { return nil }
        stage(on: table) { manager.addNewColumn() }
        guard let id = manager.workingColumns.last?.id else { return session }
        session.editor.definitionsDidChange()
        session.editor.reveal(section: .columns, entity: id)
        return session
    }

    func stageNewForeignKey(_ foreignKey: EditableForeignKeyDefinition, in table: String) async throws -> StructureEditingSession? {
        guard let manager = try await stagingManager(for: table), let session = sessions[CatalogName(table)] else { return nil }
        stage(on: table) { manager.addForeignKey(foreignKey) }
        session.editor.definitionsDidChange()
        session.editor.reveal(section: .foreignKeys, entity: foreignKey.id)
        return session
    }

    // Selects a column as it stands with this diagram's edits, so its name and type edit in the inspector.
    func revealColumn(_ name: String, in table: String) async throws -> StructureEditingSession? {
        guard try await stagingManager(for: table) != nil, let session = sessions[CatalogName(table)] else { return nil }
        guard let column = session.changeManager.workingColumns.first(where: { $0.name == name }) else {
            throw ERDiagramEditError.columnNotFound(table: table, column: name)
        }
        session.editor.reveal(section: .columns, entity: column.id)
        return session
    }

    func session(named table: String) -> StructureEditingSession? {
        sessions[CatalogName(table)]
    }

    // MARK: - Undo

    func undo() {
        guard canUndo, let table = undoTables.popLast(), let session = sessions[table] else { return }
        session.changeManager.undo()
        redoTables.append(table)
        onChange?()
    }

    func redo() {
        guard canRedo, let table = redoTables.popLast(), let session = sessions[table] else { return }
        session.changeManager.redo()
        undoTables.append(table)
        onChange?()
    }

    func discardAll() {
        guard !isSaving else { return }
        generation += 1
        for session in sessions.values {
            session.changeManager.discardChanges()
        }
        for table in Array(sessions.keys) {
            forget(table)
        }
        onChange?()
    }

    // MARK: - Review and Save

    struct Review: Equatable {
        var statements: [String] = []
        // One line per table whose statements couldn't be built, by its name.
        var failure: String?
        var warning: String?
    }

    func reviewStatements() async -> Review {
        var statements: [String] = []
        var failures: [String] = []
        var warning: String?
        for table in orderedForSave {
            guard let session = sessions[table] else { continue }
            do {
                let plan = try await session.stagedSavePlan(for: session.changeManager.getChangesArray())
                statements += plan.displayStatements
                warning = warning ?? plan.warning
            } catch {
                failures.append(String(
                    format: String(localized: "“%1$@”: %2$@", comment: "A table and why its statements couldn't be built"),
                    table.text,
                    error.localizedDescription
                ))
            }
        }
        return Review(
            statements: statements, failure: failures.isEmpty ? nil : failures.joined(separator: "\n"), warning: warning
        )
    }

    struct SaveResult: Equatable {
        let outcome: StructureSaveOutcome
        let appliedTables: [String]
    }

    // One table at a time, each through its own session. The first one that does not land stops the run,
    // so what is still staged is exactly what did not reach the database.
    func apply(coordinator: MainContentCoordinator?) async -> SaveResult {
        guard !isApplyingQueue else { return SaveResult(outcome: .refused, appliedTables: []) }
        if let conflict = columnMissingUnderStagedKey() {
            AlertHelper.showError(conflict, title: String(localized: "Couldn't Apply Changes"), window: coordinator?.contentWindow)
            return SaveResult(outcome: .refused, appliedTables: [])
        }
        isApplyingQueue = true
        defer {
            isApplyingQueue = false
            onChange?()
        }
        var applied: [String] = []
        for table in orderedForSave {
            guard let session = sessions[table] else { continue }
            let result = await session.applyStagedChanges(coordinator: coordinator)
            switch result {
            case .applied:
                forget(table)
                applied.append(table.text)
            case .nothingToApply:
                forget(table)
            case .refused, .failed:
                return SaveResult(outcome: result, appliedTables: applied)
            }
        }
        return SaveResult(outcome: applied.isEmpty ? .nothingToApply : .applied, appliedTables: applied)
    }
}
