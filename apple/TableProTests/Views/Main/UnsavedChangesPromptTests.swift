import AppKit
import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
struct UnsavedChangesPromptTests {
    private let connection = TestFixtures.makeConnection()
    private let fixture: CoordinatorFixture
    private var coordinator: MainContentCoordinator { fixture.coordinator }

    init() {
        fixture = CoordinatorFixture(connection: connection, driver: MockDatabaseDriver(connection: connection))
    }

    private func editedTab() -> UUID {
        var tab = QueryTab(title: "users", query: "SELECT * FROM users", tabType: .table, tableName: "users")
        tab.tableContext.isEditable = true
        fixture.addTab(tab)
        let edits = coordinator.changeManager(forTab: tab.id)
        edits.configureForTable(
            tableName: "users",
            columns: ["id", "name"],
            primaryKeyColumns: ["id"],
            databaseType: .mysql,
            generatedColumns: [],
            triggerReload: false
        )
        edits.recordCellChange(
            rowID: .existing(0),
            columnIndex: 1,
            columnName: "name",
            oldValue: "Alice",
            newValue: "Bob",
            originalRow: ["1", "Alice"]
        )
        return tab.id
    }

    private func answer(_ decision: DiscardDecision) {
        coordinator.answerDiscardPrompt = { _, _ in decision }
    }

    private func guardAction(onTab tabId: UUID) async -> Bool {
        await withCheckedContinuation { continuation in
            coordinator.confirmDiscardChangesIfNeeded(forTab: tabId, action: .refresh) {
                continuation.resume(returning: $0)
            }
        }
    }

    // MARK: - Discard prompt

    @Test("Cancel keeps the edits and stops the action")
    func cancelKeeps() async {
        let tabId = editedTab()
        answer(.cancel)

        #expect(await guardAction(onTab: tabId) == false)
        #expect(coordinator.changeManager(forTab: tabId).hasChanges)
    }

    @Test("Don't Save drops the edits and lets the action run")
    func dontSaveDiscards() async {
        let tabId = editedTab()
        answer(.dontSave)

        #expect(await guardAction(onTab: tabId))
        #expect(!coordinator.changeManager(forTab: tabId).hasChanges)
    }

    @Test("Save writes the tab first and lets the action run once nothing is left unsaved")
    func saveThenProceed() async {
        let tabId = editedTab()
        answer(.save)
        var savedTabs: [UUID?] = []
        let edits = coordinator.changeManager(forTab: tabId)
        coordinator.saveBeforeDiscardableAction = { savingTab in
            savedTabs.append(savingTab)
            edits.clearChangesAndUndoHistory()
            return true
        }

        #expect(await guardAction(onTab: tabId))
        #expect(savedTabs == [tabId])
    }

    @Test("After Save the action waits for the reload the save started, which would turn it away")
    func saveWaitsForItsReload() async throws {
        let tabId = editedTab()
        answer(.save)
        let edits = coordinator.changeManager(forTab: tabId)
        coordinator.saveBeforeDiscardableAction = { [coordinator] _ in
            edits.clearChangesAndUndoHistory()
            coordinator.isShowingSafeModePrompt = true
            return true
        }
        let action = Task { await guardAction(onTab: tabId) }

        try await waitUntil { coordinator.safeModePromptLoweredWaiters.count == 1 }
        coordinator.isShowingSafeModePrompt = false

        #expect(await action.value)
    }

    @Test("A save that fails, or leaves edits behind, stops the action and keeps the edits")
    func failedSaveKeeps() async {
        let tabId = editedTab()
        answer(.save)
        coordinator.saveBeforeDiscardableAction = { _ in false }
        #expect(await guardAction(onTab: tabId) == false)
        #expect(coordinator.changeManager(forTab: tabId).hasChanges)

        coordinator.saveBeforeDiscardableAction = { _ in true }
        #expect(await guardAction(onTab: tabId) == false)
        #expect(coordinator.changeManager(forTab: tabId).hasChanges)
    }

    @Test("The prompt names the table and counts its changes, and offers Save while connected")
    func promptDescribesTheTab() {
        let tabId = editedTab()
        let prompt = coordinator.discardPrompt(forTab: tabId, includingTableOperations: false)
        #expect(prompt.subject == "users")
        #expect(prompt.changeCount == 1)
        #expect(prompt.canSave)
    }

    @Test("On a read-only connection the prompt offers no Save, and a Save answer keeps the edits")
    func readOnlyBlocksSave() async {
        let tabId = editedTab()
        coordinator.toolbarState.safeModeLevel = .readOnly
        var saveCalls = 0
        coordinator.saveBeforeDiscardableAction = { _ in
            saveCalls += 1
            return true
        }
        answer(.save)

        #expect(!coordinator.discardPrompt(forTab: tabId, includingTableOperations: false).canSave)
        #expect(await guardAction(onTab: tabId) == false)
        #expect(saveCalls == 0)
        #expect(coordinator.changeManager(forTab: tabId).hasChanges)
    }

    // MARK: - Queued drops (D-22)

    private func recordPerformed() -> () -> [StagedObjectOperation] {
        var performed: [StagedObjectOperation] = []
        coordinator.stagedObjectOperationPerformer = { performed.append($0) }
        return { performed }
    }

    private var userType: DatabaseTreeUserTypeRef {
        DatabaseTreeUserTypeRef(
            database: "testdb",
            schema: "app",
            type: UserDefinedTypeInfo(name: "mood", kind: .domain, schema: "app", identity: "7")
        )
    }

    private func dropRequest(_ targets: [DatabaseContainerRef]) -> DatabaseDropRequest {
        DatabaseDropRequest(targets: targets, entityName: "Database", entityNamePlural: "Databases")
    }

    @Test("A database drop from the sidebar is staged and runs nothing until Save")
    func databaseDropWaitsForSave() async {
        let performed = recordPerformed()
        coordinator.stageContainerDrop(dropRequest([.database("sales"), .database("archive")]))

        #expect(coordinator.stagedObjectOperations.map(\.id) == [
            StagedObjectOperation.dropContainer(.database("archive"), dropsDependentObjects: false).id,
            StagedObjectOperation.dropContainer(.database("sales"), dropsDependentObjects: false).id
        ])
        #expect(performed().isEmpty)

        #expect(await coordinator.saveStagedObjectOperations(coordinator.stagedObjectEntries))
        #expect(performed().count == 2)
        #expect(coordinator.stagedObjectOperations.isEmpty)
    }

    @Test("A schema drop is staged with its cascade choice and runs on Save")
    func schemaDropWaitsForSave() async {
        let performed = recordPerformed()
        let schema = DatabaseContainerRef.schema(database: "testdb", schema: "staging")
        coordinator.stageContainerDrop(DatabaseDropRequest(
            targets: [schema], entityName: "Schema", entityNamePlural: "Schemas", dropsDependentObjects: true
        ))
        #expect(performed().isEmpty)

        #expect(await coordinator.saveStagedObjectOperations(coordinator.stagedObjectEntries))
        #expect(performed() == [.dropContainer(schema, dropsDependentObjects: true)])
    }

    @Test("A type drop is staged and runs on Save")
    func typeDropWaitsForSave() async {
        let performed = recordPerformed()
        coordinator.stageObjectOperation(.dropType(userType, cascade: false))
        #expect(performed().isEmpty)
        #expect(coordinator.stagedObjectOperations.count == 1)

        #expect(await coordinator.saveStagedObjectOperations(coordinator.stagedObjectEntries))
        #expect(performed() == [.dropType(userType, cascade: false)])
    }

    @Test("A failed drop stops the run and stays staged with everything after it")
    func failedDropStaysStaged() async {
        var performed: [StagedObjectOperation] = []
        coordinator.stagedObjectOperationPerformer = { operation in
            if case .dropContainer(let ref, _) = operation, ref.name == "archive" { throw ExecutionGateError.cancelledByUser("") }
            performed.append(operation)
        }
        coordinator.stageObjectOperation(.dropType(userType, cascade: false))
        coordinator.stageObjectOperation(.dropContainer(.database("archive"), dropsDependentObjects: false))
        coordinator.stageObjectOperation(.dropContainer(.database("sales"), dropsDependentObjects: false))

        #expect(await coordinator.saveStagedObjectOperations(coordinator.stagedObjectEntries) == false)
        #expect(performed == [.dropType(userType, cascade: false)])
        #expect(coordinator.stagedObjectOperations == [
            .dropContainer(.database("archive"), dropsDependentObjects: false),
            .dropContainer(.database("sales"), dropsDependentObjects: false)
        ])
    }

    @Test("A drop discarded while Save runs is skipped, and one staged meanwhile waits for the next Save")
    func saveRunsOnlyWhatIsStillStaged() async {
        let archive = StagedObjectOperation.dropContainer(.database("archive"), dropsDependentObjects: false)
        let sales = StagedObjectOperation.dropContainer(.database("sales"), dropsDependentObjects: false)
        let late = StagedObjectOperation.dropType(userType, cascade: false)
        var performed: [StagedObjectOperation] = []
        coordinator.stagedObjectOperationPerformer = { [coordinator] operation in
            performed.append(operation)
            guard operation == archive else { return }
            coordinator.services.databaseManager.updateSession(coordinator.connectionId) { session in
                session.pendingObjectOperations.removeAll { $0.operation == sales }
            }
            coordinator.stageObjectOperation(late)
        }
        coordinator.stageObjectOperation(archive)
        coordinator.stageObjectOperation(sales)

        #expect(await coordinator.saveStagedObjectOperations(coordinator.stagedObjectEntries))
        #expect(performed == [archive])
        #expect(coordinator.stagedObjectOperations == [late])
    }

    @Test("A second Save of the same connection's queue runs nothing while the first is running")
    func oneRunnerPerConnection() async {
        let archive = StagedObjectOperation.dropContainer(.database("archive"), dropsDependentObjects: false)
        var nested: Bool?
        coordinator.stagedObjectOperationPerformer = { [coordinator] _ in
            nested = await coordinator.saveStagedObjectOperations(coordinator.stagedObjectEntries)
        }
        coordinator.stageObjectOperation(archive)

        #expect(await coordinator.saveStagedObjectOperations(coordinator.stagedObjectEntries))
        #expect(nested == false)
    }

    @Test("A drop discarded and staged again while Save runs is a new choice and waits for the next Save")
    func restagedDropWaits() async {
        let archive = StagedObjectOperation.dropContainer(.database("archive"), dropsDependentObjects: false)
        let sales = StagedObjectOperation.dropContainer(.database("sales"), dropsDependentObjects: false)
        var performed: [StagedObjectOperation] = []
        coordinator.stagedObjectOperationPerformer = { [coordinator] operation in
            performed.append(operation)
            guard operation == archive else { return }
            coordinator.unstageObjectOperations()
            coordinator.stageObjectOperation(sales)
        }
        coordinator.stageObjectOperation(archive)
        coordinator.stageObjectOperation(sales)

        #expect(await coordinator.saveStagedObjectOperations(coordinator.stagedObjectEntries))
        #expect(performed == [archive])
        #expect(coordinator.stagedObjectOperations == [sales])
    }

    @Test("Discarding clears staged drops and comments without running them")
    func discardClearsStagedObjects() {
        let performed = recordPerformed()
        let target = DatabaseObjectTarget(
            name: "daily_totals",
            type: .view,
            schema: "app",
            scope: DatabaseScope(connectionId: connection.id, database: "testdb", schema: "app")
        )
        coordinator.stageContainerDrop(dropRequest([.database("sales")]))
        coordinator.stageComment(ObjectCommentDraft(original: nil, staged: .some("rollup")), on: target)
        #expect(coordinator.stagedObjectOperations.count == 2)
        #expect(coordinator.hasPendingDestructiveTableOps)

        coordinator.unstageObjectOperations()

        #expect(coordinator.stagedObjectOperations.isEmpty)
        #expect(performed().isEmpty)
    }

    @Test("A comment edited back to the server's value unstages the change")
    func commentBackToServerUnstages() {
        let target = DatabaseObjectTarget(
            name: "daily_totals",
            type: .view,
            schema: "app",
            scope: DatabaseScope(connectionId: connection.id, database: "testdb", schema: "app")
        )
        var draft = ObjectCommentDraft(original: "daily")
        draft.text = "weekly"
        coordinator.stageComment(draft, on: target)
        #expect(coordinator.stagedComment(on: target) == .some("weekly"))

        var reopened = ObjectCommentDraft(original: "daily", staged: coordinator.stagedComment(on: target))
        reopened.text = "daily"
        coordinator.stageComment(reopened, on: target)
        #expect(coordinator.stagedObjectOperations.isEmpty)
    }
}
