//
//  TrailingPaneRevealTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct TrailingPaneRevealTests {
    // MARK: - The decision

    // A grid click is the one ask that stores nothing; a command is the user's choice.
    @Test("Asking for a surface stores it as the user's choice")
    func askingStoresAChoice() {
        let context = Self.context()
        #expect(
            TrailingPaneCommandResolver.reveal(.inspector, context)
                == TrailingPaneCommandResolver.Reveal(opensPane: true, storesChoice: true)
        )
        #expect(
            TrailingPaneCommandResolver.reveal(.assistant, context)
                == TrailingPaneCommandResolver.Reveal(opensPane: true, storesChoice: true)
        )
    }

    @Test("An assistant the settings took away is neither opened nor stored")
    func aiOffAssistantIsRefused() {
        let context = Self.context(isAIEnabled: false)
        #expect(
            TrailingPaneCommandResolver.reveal(.assistant, context)
                == TrailingPaneCommandResolver.Reveal(opensPane: false, storesChoice: false)
        )
    }

    @Test("A grid click does not open a pane the user left on the assistant")
    func gridClickRespectsTheAssistant() {
        let context = Self.context(stored: .assistant, isOpen: false)
        #expect(!TrailingPaneCommandResolver.revealsForSelection(context))
    }

    @Test("A grid click opens a closed pane left on the inspector")
    func gridClickOpensTheInspector() {
        #expect(TrailingPaneCommandResolver.revealsForSelection(Self.context(isOpen: false)))
        #expect(!TrailingPaneCommandResolver.revealsForSelection(Self.context(isOpen: true)))
    }

    @Test("A grid click opens the inspector over a stored assistant the settings took away")
    func gridClickWithAIOff() {
        let context = Self.context(stored: .assistant, isOpen: false, isAIEnabled: false)
        #expect(TrailingPaneCommandResolver.revealsForSelection(context))
    }

    // MARK: - The window

    @Test("A grid click leaves a pane closed on the assistant closed, and the choice stored")
    func gridClickKeepsTheAssistantChoice() throws {
        let harness = try Harness()
        defer { harness.tearDown() }
        try harness.requireContent()
        harness.paneState.surface = .assistant

        harness.controller.revealInspectorForSelection()

        #expect(!harness.controller.isTrailingPaneOpen)
        #expect(harness.paneState.surface == .assistant)
    }

    @Test("A grid click opens a closed pane on the inspector")
    func gridClickOpensTheInspectorPane() throws {
        let harness = try Harness()
        defer { harness.tearDown() }
        try harness.requireContent()
        harness.paneState.surface = .inspector

        harness.controller.revealInspectorForSelection()

        #expect(harness.controller.isTrailingPaneOpen)
        #expect(harness.controller.inspectorPaneHost.shown === harness.selected.panes.inspector)
        #expect(harness.paneState.surface == .inspector)
    }

    @Test("A surface picked in the header is parented after the picker's action returns")
    func headerChoiceIsParentedOnTheNextTurn() throws {
        let harness = try Harness()
        defer { harness.tearDown() }
        try harness.requireContent()
        harness.controller.showInspector()
        #expect(harness.controller.inspectorPaneHost.shown === harness.selected.panes.inspector)
        Self.drainRunLoop()

        harness.paneState.surface = .assistant

        #expect(
            harness.controller.inspectorPaneHost.shown === harness.selected.panes.inspector,
            "The outgoing surface left the window from inside the write"
        )
        #expect(Self.turnRunLoop { harness.controller.inspectorPaneHost.shown === harness.selected.panes.assistant })
        #expect(harness.controller.isAssistantVisible)
    }

    @Test("The header sits in the trailing pane's top bar and changes with the surface")
    func headerFollowsTheSurface() throws {
        let harness = try Harness()
        defer { harness.tearDown() }
        try harness.requireContent()
        harness.controller.showInspector()
        let bar = harness.controller.trailingPaneBar
        #expect(bar.shown === harness.selected.panes.inspectorHeader)
        #expect(!harness.selected.panes.inspectorHeader.view.isDescendant(of: harness.controller.inspectorPaneHost.view))
        if #available(macOS 26.0, *) {
            let accessory = try #require(harness.controller.inspectorSplitItem.topAlignedAccessoryViewControllers.first)
            #expect(bar.view.isDescendant(of: accessory.view))
        }
        Self.drainRunLoop()

        harness.paneState.surface = .assistant

        #expect(Self.turnRunLoop { bar.shown === harness.selected.panes.assistantHeader })
        #expect(harness.selected.panes.inspectorHeader.view.superview == nil)
    }

    @Test("Only the selected workspace's inspector is on screen, and only while the pane is open")
    func inspectorIsOnScreenOnlyForTheSelectedOpenPane() throws {
        let harness = try Harness()
        defer { harness.tearDown() }
        try harness.requireContent()
        let backgroundConnection = TestFixtures.makeConnection(name: "Background")
        let backgroundState = TrailingPaneState()
        let background = ConnectionWorkspace(
            connectionId: backgroundConnection.id,
            payload: nil,
            autoConnect: false,
            payloadConnection: backgroundConnection,
            session: nil,
            sessionState: nil,
            trailingPaneState: backgroundState,
            phase: .idle
        )
        harness.controller.workspaces.insert(background, select: false)
        defer {
            harness.controller.workspaces.remove(background.connectionId)
            background.teardown()
        }
        harness.paneState.surface = .inspector
        #expect(!harness.paneState.inspector.isOnScreen)

        harness.controller.showInspector()
        #expect(harness.paneState.inspector.isOnScreen)
        #expect(!backgroundState.inspector.isOnScreen)

        harness.controller.showAssistant()
        #expect(!harness.paneState.inspector.isOnScreen)

        harness.controller.showInspector()
        harness.controller.workspaces.select(background.connectionId)
        #expect(!harness.paneState.inspector.isOnScreen)
        #expect(backgroundState.inspector.isOnScreen)

        harness.controller.workspaces.select(harness.selected.connectionId)
        #expect(harness.paneState.inspector.isOnScreen)
        #expect(!backgroundState.inspector.isOnScreen)

        harness.controller.hideTrailingPane()
        #expect(!harness.paneState.inspector.isOnScreen)
    }

    // MARK: - Table Info

    @Test("Table Info shows once a table tab's rows arrive, with no pane switch")
    func tableInfoShowsOnceTheRowsArrive() async throws {
        let harness = try Harness(type: .pglite)
        defer { harness.tearDown() }
        try harness.requireContent()
        harness.controller.showInspector()
        _ = try await harness.openTableTabBeforeItsRows("orders")

        harness.driver.resumeUserQuery()

        try await waitUntil { harness.paneState.inspector.context.tableMetadata != nil }
        #expect(harness.paneState.inspector.context.tableMetadata?.tableName == "orders")
        #expect(harness.driver.fetchTableMetadataCalls == ["orders"])
    }

    @Test("An edited comment reaches Table Info")
    func editedCommentReachesTableInfo() async throws {
        let harness = try Harness(type: .pglite)
        defer { harness.tearDown() }
        try harness.requireContent()
        harness.controller.showInspector()
        harness.driver.tableCommentToReturn = "old"
        let tab = try await harness.openTableTabBeforeItsRows("orders")
        harness.driver.resumeUserQuery()
        try await waitUntil { harness.paneState.inspector.context.tableMetadata?.comment == "old" }
        let coordinator = try #require(harness.selected.sessionState?.coordinator)
        let shown = try #require(coordinator.tabManager.tabs.first { $0.id == tab.id })

        harness.driver.tableCommentToReturn = "new"
        coordinator.applyObjectChange(DatabaseObjectChange(
            connectionId: coordinator.connectionId,
            scope: DatabaseScope(
                connectionId: coordinator.connectionId,
                database: shown.tableContext.resolvedDatabaseName(browsing: coordinator.browseDatabaseName),
                schema: shown.tableContext.schemaName
            ),
            name: "orders",
            kind: .comment
        ))

        try await waitUntil { harness.paneState.inspector.context.tableMetadata?.comment == "new" }
    }

    // MARK: - Helpers

    private static func context(
        stored: TrailingPaneSurface = .inspector,
        isOpen: Bool = false,
        isAIEnabled: Bool = true
    ) -> TrailingPaneCommandResolver.Context {
        TrailingPaneCommandResolver.Context(
            storedSurface: stored,
            isPaneOpen: isOpen,
            isAIEnabled: isAIEnabled,
            hasContent: true
        )
    }

    private static func turnRunLoop(until condition: () -> Bool) -> Bool {
        for _ in 0 ..< 200 {
            if condition() { return true }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.01))
        }
        return condition()
    }

    private static func drainRunLoop() {
        for _ in 0 ..< 20 {
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.01))
        }
    }

    @MainActor
    private struct Harness {
        let controller: MainSplitViewController
        let selected: ConnectionWorkspace
        let paneState: TrailingPaneState
        let window: NSWindow
        let driver: MockDatabaseDriver
        private let connection: DatabaseConnection
        private let suite: EphemeralDefaults

        init(type: DatabaseType = .mysql) throws {
            connection = TestFixtures.makeConnection(name: "Trailing", type: type)
            suite = try EphemeralDefaults()
            let defaults = suite.defaults
            let registryDirectory = FileManager.default.temporaryDirectory
                .appendingPathComponent("TrailingPaneRevealTests-\(UUID().uuidString)", isDirectory: true)
            paneState = TrailingPaneState(
                connectionId: connection.id,
                defaults: defaults,
                sessionRegistry: AgentSessionRegistry(store: AgentSessionStore(directory: registryDirectory))
            )
            selected = ConnectionWorkspace(
                connectionId: connection.id,
                payload: nil,
                autoConnect: false,
                payloadConnection: connection,
                session: nil,
                sessionState: nil,
                trailingPaneState: paneState,
                phase: .connecting
            )
            controller = MainSplitViewController(payload: nil, sessionState: nil, adopting: selected)

            window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 1_200, height: 700),
                styleMask: [.titled],
                backing: .buffered,
                defer: false
            )
            window.isReleasedWhenClosed = false
            window.contentViewController = controller
            window.orderFront(nil)

            driver = MockDatabaseDriver(connection: connection)
            var session = ConnectionSession(connection: connection, driver: driver)
            session.status = .connected
            DatabaseManager.shared.injectSession(session, for: connection.id)
            controller.refreshFromActiveSessions()
            closePane()
        }

        func requireContent() throws {
            try #require(selected.trailingPaneState === paneState, "The window replaced the connection's pane state")
            try #require(controller.currentPane == .content, "The connection has no content behind it")
        }

        func openTableTabBeforeItsRows(_ tableName: String) async throws -> QueryTab {
            let tabManager = try #require(selected.sessionState?.tabManager)
            driver.pausesNextUserQuery = true
            let tab = QueryTab(
                title: tableName,
                query: "SELECT * FROM \(tableName)",
                tabType: .table,
                tableName: tableName
            )
            tabManager.adoptTab(tab)
            try await waitUntil { driver.isHoldingUserQuery }
            try await waitUntil { paneState.inspector.context.subject.title?.hasSuffix(tableName) == true }
            return tab
        }

        static func menuItem(_ action: Selector) -> NSMenuItem {
            NSMenuItem(title: "", action: action, keyEquivalent: "")
        }

        func closePane() {
            if controller.isTrailingPaneOpen { controller.hideTrailingPane() }
        }

        func tearDown() {
            closePane()
            window.orderOut(nil)
            window.contentViewController = nil
            selected.teardown()
            DatabaseManager.shared.removeSession(for: connection.id)
            suite.defaults.removePersistentDomain(forName: suite.suiteName)
        }
    }
}
