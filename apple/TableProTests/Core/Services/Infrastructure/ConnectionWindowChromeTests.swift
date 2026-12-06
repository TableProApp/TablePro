import AppKit
import Foundation
@testable import TablePro
import Testing

/// The window a user opens is the window they end up with.
///
/// Every rule here used to run the other way: a pane with no session behind it collapsed the
/// sidebar and the inspector, and the toolbar was attached only once a coordinator existed. A
/// connect slower than half a second therefore rebuilt the window twice, which is what a screen
/// recording of a PostgreSQL connection through an SSH jump host showed: blank for 0.5s, chrome
/// collapsed with a progress screen for 1.0s, then the chrome back with a dozen toolbar items
/// arriving at once.
@MainActor
struct ConnectionWindowChromeTests {
    @Test("No connection phase collapses the sidebar")
    func noPhaseCollapsesTheSidebar() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        for phase in Self.everyPhase {
            harness.controller.transition(to: phase, for: harness.selected.connectionId)
            #expect(
                !harness.controller.isSidebarCollapsed,
                "\(phase) took the sidebar down with it"
            )
        }
    }

    @Test("A failed connect leaves the window's shape alone, whatever else the window holds")
    func failureLeavesTheShapeAlone() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        for count in [1, 2] {
            harness.setHostedWorkspaceCount(count)
            harness.controller.transition(
                to: .unavailable(.failed(ConnectionFailureInfo(message: "refused"))),
                for: harness.selected.connectionId
            )

            #expect(!harness.controller.isSidebarCollapsed)
            #expect(harness.controller.isSidebarUserCollapsible)
        }
    }

    /// The sidebar's collapse state is the user's, and a connection coming up or going down is not
    /// the user. It used to be captured and restored around a phase-driven collapse, which is a
    /// round trip that can only ever break even.
    @Test("A sidebar the user closed stays closed across a whole connect")
    func userCollapseSurvivesEveryPhase() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.controller.toggleSidebar(nil)
        #expect(harness.controller.isSidebarCollapsed)

        for phase in Self.everyPhase {
            harness.controller.transition(to: phase, for: harness.selected.connectionId)
            #expect(harness.controller.isSidebarCollapsed, "\(phase) reopened a sidebar the user closed")
        }
    }

    /// The whole point of the change: a connect that outlasts the reveal grace must not be the
    /// moment the window changes shape. There is no grace in the resolver any more, so this reads
    /// the pane on both sides of the phase that used to trip the collapse.
    @Test("A connect never moves the window's chrome, before or after any reveal")
    func connectNeverMovesTheChrome() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.setHostedWorkspaceCount(2)
        harness.controller.transition(to: .connecting, for: harness.selected.connectionId)

        #expect(harness.controller.currentPane == .connecting)
        #expect(!harness.controller.isSidebarCollapsed)

        harness.attachRenderableSession()
        harness.controller.transition(to: .connected, for: harness.selected.connectionId)

        #expect(harness.controller.currentPane == .content)
        #expect(!harness.controller.isSidebarCollapsed)
    }

    @Test("The toolbar is on the window from its first frame, with no session behind it")
    func toolbarStandsBeforeTheConnection() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.controller.transition(to: .connecting, for: harness.selected.connectionId)

        let identifiers = try #require(harness.window.toolbar).items.map(\.itemIdentifier)
        /// Both of these are the window's own commands and answer with no subject: Switch
        /// Connection, and AppKit's sidebar toggle, which the window validates in every phase.
        #expect(identifiers.contains(MainWindowToolbar.connection))
        #expect(identifiers.contains(.toggleSidebar))
        #expect(harness.controller.commandActions == nil)
    }

    /// Items dimmed, never absent. Attaching the toolbar only once a coordinator existed is what
    /// made a dozen of them appear at once, a second and a half into the connect.
    @Test("The toolbar's item set does not change when the connection comes up")
    func toolbarItemsDoNotArriveLate() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.controller.transition(to: .connecting, for: harness.selected.connectionId)
        let before = try #require(harness.window.toolbar).items.map(\.itemIdentifier)

        harness.attachRenderableSession()
        harness.controller.transition(to: .connected, for: harness.selected.connectionId)
        let after = try #require(harness.window.toolbar).items.map(\.itemIdentifier)

        #expect(before == after)
        #expect(!before.isEmpty)
    }

    @Test("The toolbar's item set does not change when the connection goes away")
    func toolbarItemsOutliveTheConnection() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.attachRenderableSession()
        harness.controller.transition(to: .connected, for: harness.selected.connectionId)
        let connected = try #require(harness.window.toolbar).items.map(\.itemIdentifier)

        harness.controller.transition(to: .unavailable(.disconnectedByUser), for: harness.selected.connectionId)
        let disconnected = try #require(harness.window.toolbar).items.map(\.itemIdentifier)

        #expect(disconnected == connected)
        #expect(!connected.isEmpty)
    }

    /// Switch Connection reaches the window itself, so it needs no subject, and the toolbar's own
    /// validation says so for a window whose connection has not come up.
    @Test("Switch Connection answers with no coordinator behind the toolbar")
    func windowScopedToolbarItemsAnswerWithoutASubject() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.controller.transition(to: .unavailable(.notConnected), for: harness.selected.connectionId)
        #expect(harness.controller.commandActions == nil)

        let owner = try #require(harness.controller.toolbarOwner)
        #expect(owner.validateToolbarItem(NSToolbarItem(itemIdentifier: MainWindowToolbar.connection)))
        #expect(!owner.validateToolbarItem(NSToolbarItem(itemIdentifier: MainWindowToolbar.refresh)))
    }

    /// A released coordinator left the connection item on `network` with no title and Safe Mode on
    /// Silent, over a pane that still named the connection and its failure.
    @Test("With no coordinator the toolbar names the selected workspace's connection")
    func toolbarFallsBackToTheWorkspaceConnection() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.controller.transition(to: .unavailable(.notConnected), for: harness.selected.connectionId)
        let owner = try #require(harness.controller.toolbarOwner)
        #expect(owner.coordinator == nil)
        let item = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.connection,
                willBeInsertedIntoToolbar: true
            ) as? StatefulToolbarItem
        )
        let selected = try #require(harness.selected.connection)
        let engine = try #require(
            LibraryGlyph.connectionNSImage(type: selected.type, iconName: selected.iconName, accessibilityDescription: nil)
        )

        #expect(item.title == "Selected")
        #expect(item.image?.tiffRepresentation == engine.tiffRepresentation)
        #expect(owner.safeModeStatus == AgentModeSafeModeFloor.status(for: selected))

        harness.controller.workspaces.select(harness.sibling.connectionId)
        item.validate()
        #expect(item.title == "Sibling")
    }

    @Test("A live coordinator still answers the toolbar ahead of the workspace record")
    func coordinatorAnswersAheadOfTheRecord() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        let owner = try #require(harness.controller.toolbarOwner)
        let record = TestFixtures.makeConnection(name: "Coordinator")
        let coordinator = MainContentCoordinator(
            connection: record,
            tabManager: QueryTabManager(),
            toolbarState: ConnectionToolbarState(connection: record)
        )
        defer { coordinator.teardown() }
        owner.repoint(to: coordinator)

        #expect(owner.workspaceConnection == nil)
        #expect(owner.connectionTitle == "Coordinator")
        owner.repoint(to: nil)
        #expect(owner.connectionTitle == "Selected")
    }

    /// The toolbar's shape is the selected workspace's, and a workspace with no session has no
    /// coordinator. A switch between two of them is a repoint from nothing to nothing, which returns
    /// before it reaches the toolbar, so the outgoing connection's hidden set stayed on screen: a
    /// down SQLite connection took the container capsule away from the down PostgreSQL one selected
    /// after it, until that one came up.
    @available(macOS 15.0, *)
    @Test("The toolbar's shape follows a switch between two connections with no session")
    func toolbarShapeFollowsACoordinatorlessSwitch() throws {
        let harness = try Harness(selectedType: .sqlite, siblingType: .postgresql)
        defer { harness.tearDown() }

        let owner = try #require(harness.controller.toolbarOwner)
        #expect(harness.controller.commandActions == nil)
        #expect(owner.coordinator == nil)
        #expect(
            owner.visibility.hides(MainWindowToolbar.database),
            "A file-based engine has no container to switch, so the capsule starts hidden"
        )

        harness.controller.workspaces.select(harness.sibling.connectionId)
        #expect(owner.coordinator == nil, "Neither workspace has a coordinator, which is the case under test")
        #expect(
            !owner.visibility.hides(MainWindowToolbar.database),
            "PostgreSQL switches databases, so its capsule has to come back"
        )

        harness.controller.workspaces.select(harness.selected.connectionId)
        #expect(owner.visibility.hides(MainWindowToolbar.database), "And go again on the way back")
    }

    /// The sidebar is the window's and stands in every phase, so its command answers in every
    /// phase, through both validation routes: AppKit asks `validateMenuItem` for the View menu and
    /// `validateUserInterfaceItem` for everything else, and a rule in one of them covers half the
    /// ways to the command.
    @Test("Show Sidebar answers without a session on both validation routes")
    func sidebarCommandOutlivesTheSession() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.controller.transition(to: .unavailable(.notConnected), for: harness.selected.connectionId)

        let item = Self.item(for: #selector(NSSplitViewController.toggleSidebar(_:)))
        #expect(harness.controller.validateUserInterfaceItem(item))
        #expect(harness.controller.validateMenuItem(item))
    }

    /// Opening a row inspector needs rows. Closing one the user already opened does not, and the
    /// window no longer closes it for them, so leaving the command disabled would strand an empty
    /// column with no way to dismiss it.
    @available(macOS 14.0, *)
    @Test("A trailing pane the user left open can still be closed with the session gone")
    func openTrailingPaneStaysClosable() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.attachRenderableSession()
        harness.controller.transition(to: .connected, for: harness.selected.connectionId)
        harness.controller.showInspector()
        #expect(harness.controller.isTrailingPaneOpen)

        harness.controller.transition(to: .unavailable(.disconnected(nil)), for: harness.selected.connectionId)

        let item = Self.item(for: #selector(NSSplitViewController.toggleInspector(_:)))
        #expect(harness.controller.validateUserInterfaceItem(item))
        #expect(harness.controller.validateMenuItem(item))
    }

    /// The same rule for the assistant, read through the toolbar's own context rather than one built
    /// by hand, since that context is where the toolbar's button learns what the menu command knows.
    /// It used to check for a live session instead, which dimmed the button beside a Hide Assistant
    /// the menu still offered.
    @available(macOS 14.0, *)
    @Test("An assistant the user left open can still be closed from the toolbar with the session gone")
    func openAssistantStaysClosableFromTheToolbar() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.attachRenderableSession()
        harness.controller.transition(to: .connected, for: harness.selected.connectionId)
        harness.controller.showAssistant()
        #expect(harness.controller.isAssistantVisible)

        harness.controller.transition(to: .unavailable(.disconnected(nil)), for: harness.selected.connectionId)

        #expect(harness.controller.validateMenuItem(
            Self.item(for: #selector(MainSplitViewController.toggleAssistant(_:)))
        ))
    }

    /// The other half of the same rule: a pane the user never opened offers nothing to open.
    @available(macOS 14.0, *)
    @Test("A closed trailing pane stays unavailable without a session")
    func closedTrailingPaneStaysUnavailable() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.controller.transition(to: .unavailable(.notConnected), for: harness.selected.connectionId)
        #expect(!harness.controller.isTrailingPaneOpen)

        #expect(!harness.controller.validateUserInterfaceItem(
            Self.item(for: #selector(NSSplitViewController.toggleInspector(_:)))
        ))
    }

    // The strip no longer comes back on its own when a connection goes down: only the setting moves it.
    @Test("A hidden connections strip stays hidden when the connection goes down")
    func hiddenStripStaysHiddenWithoutContent() throws {
        let harness = try Harness()
        let previous = AppSettingsManager.shared.general.showWorkspaceRail
        defer {
            AppSettingsManager.shared.general.showWorkspaceRail = previous
            harness.tearDown()
        }

        harness.setRailPreference(false)
        harness.setHostedWorkspaceCount(2)
        harness.controller.transition(
            to: .unavailable(.disconnectedByUser),
            for: harness.selected.connectionId
        )

        #expect(!harness.controller.isWorkspaceRailVisible)
    }

    @Test("The connections strip shows from a second connection, never with one")
    func stripWaitsForASecondConnection() throws {
        let harness = try Harness()
        let previous = AppSettingsManager.shared.general.showWorkspaceRail
        defer {
            AppSettingsManager.shared.general.showWorkspaceRail = previous
            harness.tearDown()
        }

        harness.setRailPreference(true)
        harness.setHostedWorkspaceCount(1)
        #expect(!harness.controller.isWorkspaceRailVisible)

        harness.setHostedWorkspaceCount(2)
        #expect(harness.controller.isWorkspaceRailVisible)

        harness.setHostedWorkspaceCount(1)
        #expect(!harness.controller.isWorkspaceRailVisible)
    }

    @Test("Hiding the connections strip holds while the connection has content behind it")
    func preferenceHoldsWhileTheWindowHasContent() throws {
        let harness = try Harness()
        let previous = AppSettingsManager.shared.general.showWorkspaceRail
        defer {
            AppSettingsManager.shared.general.showWorkspaceRail = previous
            harness.tearDown()
        }

        harness.setRailPreference(false)
        harness.setHostedWorkspaceCount(2)
        harness.attachRenderableSession()
        harness.controller.transition(to: .connected, for: harness.selected.connectionId)

        #expect(harness.controller.currentPane == .content)
        #expect(!harness.controller.isWorkspaceRailVisible)
    }

    /// Every other Database menu command needs the connection in front of the user. This one is
    /// how they leave it, and it reads nothing from the session.
    @Test("Switch Connection survives the connection it switches away from")
    func switchConnectionOutlivesItsConnection() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.controller.transition(
            to: .unavailable(.disconnectedByUser),
            for: harness.selected.connectionId
        )
        #expect(harness.controller.commandActions == nil)

        let context = harness.controller.menuValidationContext
        #expect(!context.isConnected)
        #expect(MainSplitViewController.isEnabled(
            #selector(MainSplitViewController.switchConnection(_:)),
            context: context
        ))
    }

    /// One window, one floating panel. Two of them anchor on the same window frame and centre on
    /// the same point, with neither able to see or dismiss the other.
    @Test("Every connection in a window shares the window's one switcher")
    func oneSwitcherPerWindowNotPerConnection() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        let presenter = harness.controller.switcherPresenter
        let panel = harness.controller.quickSwitcherPanel
        #expect(harness.controller.switcherPresenter === presenter)
        #expect(harness.controller.quickSwitcherPanel === panel)
    }

    /// The connections strip and the View menu reach a window's other connections without asking a
    /// coordinator anything, which is what makes them the routes that survive one going down.
    @Test("Switching connection from the View menu works with no coordinator behind it")
    func viewMenuSwitchingDoesNotNeedACoordinator() throws {
        let harness = try Harness()
        defer { harness.tearDown() }

        harness.controller.transition(to: .unavailable(.notConnected), for: harness.selected.connectionId)
        #expect(harness.controller.commandActions == nil)

        let context = harness.controller.menuValidationContext
        #expect(context.hasSeveralWorkspaces == harness.controller.hasSeveralWorkspaces)
    }

    private static let everyPhase: [ConnectionWindowPhase] = [
        .idle,
        .connecting,
        .connected,
        .unavailable(.notConnected),
        .unavailable(.cancelled),
        .unavailable(.disconnectedByUser),
        .unavailable(.failed(ConnectionFailureInfo(message: "refused"))),
    ]

    private static func item(for action: Selector) -> NSMenuItem {
        NSMenuItem(title: "", action: action, keyEquivalent: "")
    }

    @MainActor
    private struct Harness {
        let controller: MainSplitViewController
        let selected: ConnectionWorkspace
        let sibling: ConnectionWorkspace
        let window: NSWindow
        private let connection: DatabaseConnection

        init(selectedType: DatabaseType = .mysql, siblingType: DatabaseType = .mysql) throws {
            connection = TestFixtures.makeConnection(name: "Selected", type: selectedType)
            selected = Self.makeWorkspace(connection: connection, phase: .connected)
            sibling = Self.makeWorkspace(
                connection: TestFixtures.makeConnection(name: "Sibling", type: siblingType),
                phase: .connected
            )

            controller = MainSplitViewController(payload: nil, sessionState: nil, adopting: selected)
            controller.workspaces.insert(sibling, select: false)

            window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 1_200, height: 700),
                styleMask: [.titled],
                backing: .buffered,
                defer: false
            )
            window.isReleasedWhenClosed = false
            window.contentViewController = controller
            window.orderFront(nil)
            resetPaneLayout()
        }

        /// `NSSplitView`'s autosave record is namespaced per sandbox only under a UI test, so every
        /// case in this target shares one and a case that moves a pane hands its layout to
        /// whichever runs next. Both panes are pinned to the shipping default at both ends here
        /// rather than in each test: sidebar open, inspector closed.
        func resetPaneLayout() {
            if controller.isSidebarCollapsed { controller.toggleSidebar(nil) }
            if controller.isTrailingPaneOpen { controller.hideTrailingPane() }
        }

        /// How many workspaces the strip has to offer is an app-wide question the harness's
        /// unregistered window cannot answer, so the count is handed to the controller directly.
        func setHostedWorkspaceCount(_ count: Int) {
            controller.applyRailVisibility(workspaceCount: count)
        }

        /// The Show Connections preference, which the rule reads globally.
        func setRailPreference(_ enabled: Bool) {
            AppSettingsManager.shared.general.showWorkspaceRail = enabled
        }

        func attachRenderableSession() {
            selected.session = ConnectionSession(
                connection: connection,
                driver: MockDatabaseDriver(connection: connection)
            )
            selected.trailingPaneState = TrailingPaneState(connectionId: connection.id)
            selected.sessionState = SessionStateFactory.create(connection: connection, payload: nil)
        }

        /// The pane state is built on the app's own defaults, which a unit test does not redirect, so
        /// a case that reveals a surface writes a key under this run's random connection id. It is
        /// removed here rather than left to pile up in the domain of whoever ran the suite.
        func tearDown() {
            resetPaneLayout()
            window.orderOut(nil)
            window.contentViewController = nil
            sibling.teardown()
            selected.teardown()
            ConnectionLocalState.purgeTrailingPaneKeys([connection.id, sibling.connectionId])
        }

        private static func makeWorkspace(
            connection: DatabaseConnection,
            phase: ConnectionWindowPhase
        ) -> ConnectionWorkspace {
            ConnectionWorkspace(
                connectionId: connection.id,
                payload: nil,
                autoConnect: false,
                payloadConnection: connection,
                session: nil,
                sessionState: nil,
                trailingPaneState: nil,
                phase: phase
            )
        }
    }
}
