//
//  CoordinatorRewindTests.swift
//  TableProTests
//

import AppKit
import Combine
import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct CoordinatorRewindTests {
    private let fixture: CoordinatorFixture
    private let driver: ScriptAnsweringDriver
    // A failure reports in a sheet on this window rather than in a modal alert nothing answers.
    private let window: NSWindow
    private let tabId: UUID
    private var coordinator: MainContentCoordinator { fixture.coordinator }

    init() {
        let connection = TestFixtures.makeConnection()
        driver = ScriptAnsweringDriver(connection: connection, statementAnswer: { sql in
            guard sql.hasPrefix("SELECT") else {
                return QueryResult(
                    columns: [], columnTypes: [], rows: [], rowsAffected: 1, executionTime: 0, error: nil
                )
            }
            return ScriptAnsweringDriver.resultSet(columns: ["id", "name"], rows: [["k7", "Grace"]])
        })
        fixture = CoordinatorFixture(connection: connection)
        var session = ConnectionSession(connection: connection, driver: driver)
        session.status = .connected
        session.browseDatabase = connection.database
        DatabaseManager.shared.injectSession(session, for: connection.id)
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: true
        )
        window.isReleasedWhenClosed = false
        fixture.coordinator.contentWindow = window
        fixture.coordinator.executionGate = AlwaysAllowGate()
        tabId = fixture.addTab(
            QueryTab(title: "users", query: "SELECT * FROM users", tabType: .table, tableName: "users")
        ).id
    }

    private func finish() {
        window.orderOut(nil)
        DatabaseManager.shared.removeSession(for: fixture.connection.id)
    }

    private func stageEdit() {
        let edits = coordinator.changeManager(forTab: tabId)
        edits.configureForTable(
            tableName: "users", columns: ["id", "name"], primaryKeyColumns: ["id"], databaseType: .mysql,
            generatedColumns: [], triggerReload: false
        )
        edits.recordCellChange(
            rowID: .existing(0), columnIndex: 1, columnName: "name", oldValue: "Lin", newValue: "Bo",
            originalRow: ["k9", "Lin"]
        )
    }

    private func record(of table: String, over baseTable: String? = nil) throws -> RewindRecord {
        let scope = try #require(coordinator.selectedTabScope)
        let target = DataWriteTarget(database: scope.database, schema: scope.schema, table: table)
        return RewindRecord(
            id: UUID(), historyId: nil, connectionId: fixture.connection.id, databaseType: .mysql, target: target,
            capturedAt: Date(), generatedColumns: [], identityColumns: [],
            operations: [RowWriteOperation(
                kind: .update, target: target, columns: ["id", "name"], primaryKeyColumns: ["id"],
                preImage: ["k7", "Ada"], postImage: ["k7", "Grace"], writtenColumns: ["name"], refusal: nil
            )],
            writtenThroughView: baseTable == nil ? nil : true,
            viewBaseTable: baseTable.map { DataWriteTarget(database: scope.database, schema: scope.schema, table: $0) }
        )
    }

    private func present(_ record: RewindRecord, answering decision: DiscardDecision) async throws -> [DiscardPrompt] {
        var asked: [DiscardPrompt] = []
        coordinator.answerDiscardPrompt = { prompt, _ in
            asked.append(prompt)
            return decision
        }
        await coordinator.presentRewind(for: record, scope: try #require(coordinator.selectedTabScope))
        return asked
    }

    @Test("Cancel keeps the unsaved edits and never prepares the restore")
    func cancelKeepsTheEdits() async throws {
        defer { finish() }
        stageEdit()

        let asked = try await present(record(of: "users"), answering: .cancel)

        #expect(asked.map(\.consequence) == [DiscardAction.restore.consequence])
        #expect(coordinator.changeManager(forTab: tabId).hasChanges)
        #expect(coordinator.rewindPlan == nil)
        #expect(driver.sentStatements.isEmpty)
    }

    @Test("Don't Save drops the edits, then the review opens")
    func dontSaveOpensTheReview() async throws {
        defer { finish() }
        stageEdit()

        let asked = try await present(record(of: "users"), answering: .dontSave)

        #expect(asked.count == 1)
        #expect(!coordinator.changeManager(forTab: tabId).hasChanges)
        #expect(coordinator.rewindPlan?.restorableCount == 1)
    }

    @Test("A restore of another table leaves this one's edits alone and asks nothing")
    func anotherTableAsksNothing() async throws {
        defer { finish() }
        stageEdit()

        let asked = try await present(record(of: "orders"), answering: .cancel)

        #expect(asked.isEmpty)
        #expect(coordinator.changeManager(forTab: tabId).hasChanges)
        #expect(coordinator.rewindPlan?.restorableCount == 1)
    }

    @Test("A restore tells every tab which table it wrote, and through a view the table under it", arguments: [
        nil, "people"
    ])
    func restoreAnnouncesItsTables(baseTable: String?) async throws {
        defer { finish() }
        _ = try await present(record(of: "users", over: baseTable), answering: .cancel)
        let connectionId = fixture.connection.id
        var changes: [DatabaseObjectChange] = []
        let subscription = AppCommands.shared.objectChanged
            .filter { $0.connectionId == connectionId }
            .sink { changes.append($0) }
        defer { subscription.cancel() }

        await coordinator.applyRewind()

        let scope = try #require(coordinator.selectedTabScope)
        #expect(coordinator.rewindPlan == nil)
        #expect(changes.map(\.name) == ["users", baseTable].compactMap { $0 })
        #expect(changes.allSatisfy { $0.kind == .rows && $0.scope == scope && $0.originTabId == nil })
    }
}
