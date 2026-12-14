//
//  WorkspaceRailServerToolTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProConnectionLibrary
import Testing

@MainActor
struct WorkspaceRailServerToolTests {
    private static let dashboard = String(localized: "Server Dashboard")
    private static let insights = String(localized: "Query Insights")

    private static func context(
        isConnected: Bool = true,
        supportsServerDashboard: Bool = true
    ) -> MenuValidationContext {
        var context = MenuValidationContext()
        context.hasSelectedWorkspace = true
        context.isConnected = isConnected
        context.supportsServerDashboard = supportsServerDashboard
        return context
    }

    private static func offered(_ context: MenuValidationContext) -> [String] {
        WorkspaceRailViewController.serverTools(offeredWith: context).map(\.title)
    }

    @Test("A browsing connection gets both tools in the Database menu's order")
    func browsingOffersBoth() {
        #expect(Self.offered(Self.context()) == [Self.dashboard, Self.insights])
    }

    @Test("An engine without a dashboard gets Query Insights only")
    func dashboardFollowsTheEngine() {
        #expect(Self.offered(Self.context(supportsServerDashboard: false)) == [Self.insights])
    }

    @Test("A connection that is not live gets neither")
    func neitherWithoutALiveConnection() {
        #expect(Self.offered(Self.context(isConnected: false)).isEmpty)
    }

    @Test("Each tool runs the menu bar's own command")
    func toolsRunTheMenuBarCommands() {
        let commands = WorkspaceRailViewController.serverTools(offeredWith: Self.context()).map(\.command)
        #expect(commands == [
            #selector(MainSplitViewController.showServerDashboard(_:)),
            #selector(MainSplitViewController.showQueryInsights(_:)),
        ])
    }

    private static func entry(
        status: ConnectionDisplayStatus = .connected,
        holdsSession: Bool = true
    ) -> WorkspaceRailEntry {
        WorkspaceRailEntry(
            workspace: WorkspaceID(connectionId: UUID(), container: ""),
            connection: TestFixtures.makeConnection(name: "Primary", type: .postgresql),
            status: status,
            holdsSession: holdsSession
        )
    }

    private static func layout(of menu: NSMenu) -> [String] {
        menu.items.map { $0.isSeparatorItem ? "---" : $0.title }
    }

    @Test("The tools sit in their own group, targeted at the rail and naming the row, with no chord")
    func toolItemsAreGroupedAndNameTheRow() {
        let rail = WorkspaceRailViewController()
        let entry = Self.entry()
        let tools = WorkspaceRailViewController.serverTools(offeredWith: Self.context())
        let menu = NSMenu()

        rail.populate(menu, for: entry, serverTools: tools)

        let close = String(format: String(localized: "Close Connection “%@”"), entry.connection.name)
        #expect(Self.layout(of: menu) == [
            Self.dashboard, Self.insights, "---", String(localized: "Disconnect"), "---", close,
        ])
        for tool in tools {
            let item = menu.items.first { $0.title == tool.title }
            #expect(item?.action == tool.railAction)
            #expect(item?.target === rail)
            #expect(item?.representedObject as? WorkspaceID == entry.workspace)
            #expect(item?.keyEquivalent.isEmpty == true, "\(tool.title) draws a chord the row cannot run")
        }
    }

    @Test("The terminal's tool takes its title from the row's client and runs on the rail, naming the workspace it opens")
    func terminalToolNamesTheRowsClient() throws {
        let lead = Self.entry()
        let entry = WorkspaceRailEntry(
            workspace: WorkspaceID(connectionId: lead.workspace.connectionId, container: "shop"),
            connection: lead.connection,
            status: lead.status,
            holdsSession: lead.holdsSession
        )
        let connectionWide = WorkspaceID(connectionId: entry.workspace.connectionId, container: "")
        #expect(WorkspaceRailViewController.terminalTool(offering: nil, for: connectionWide) == nil)
        let tool = try #require(WorkspaceRailViewController.terminalTool(
            offering: TerminalCLIRegistry.mariadb, for: connectionWide
        ))
        #expect(tool.title == String(localized: "Open in mariadb"))
        #expect(tool.command == #selector(MainSplitViewController.openTerminalClient(_:)))

        let rail = WorkspaceRailViewController()
        let menu = NSMenu()
        rail.populate(menu, for: entry, serverTools: WorkspaceRailViewController.serverTools(offeredWith: Self.context()) + [tool])

        #expect(Array(Self.layout(of: menu).prefix(4)) == [Self.dashboard, Self.insights, tool.title, "---"])
        let item = menu.items.first { $0.title == tool.title }
        #expect(item?.action == tool.railAction)
        #expect(item?.target === rail)
        #expect(item?.representedObject as? WorkspaceID == connectionWide)
        #expect(item?.keyEquivalent.isEmpty == true)
        let dashboard = menu.items.first { $0.title == Self.dashboard }
        #expect(dashboard?.representedObject as? WorkspaceID == entry.workspace)
    }

    @Test("A row's client opens the database the row names, not the one its connection browses", arguments: [
        ("reports", ContainerSwitchTarget?.some(.database), "reports"),
        ("", .some(.database), "shop"),
        ("analytics", .some(.schema), "shop"),
        ("", nil, "shop"),
    ])
    func terminalDatabaseIsTheRows(_ container: String, _ target: ContainerSwitchTarget?, _ expected: String) {
        #expect(MainContentCoordinator.terminalDatabase(container: container, target: target, browsing: "shop") == expected)
    }

    @Test("No tools leaves no empty group behind")
    func noToolsNoSeparator() {
        let entry = Self.entry()
        let menu = NSMenu()

        WorkspaceRailViewController().populate(menu, for: entry, serverTools: [])

        let close = String(format: String(localized: "Close Connection “%@”"), entry.connection.name)
        #expect(Self.layout(of: menu) == [String(localized: "Disconnect"), "---", close])
    }

    @Test("A row offers the command its state calls for, and Disconnect only while a driver is held", arguments: [
        (ConnectionDisplayStatus.notConnected, true, ["Connect", "---"]),
        (.failed(cause: "refused"), false, ["Connect", "---"]),
        (.connecting, true, ["Stop Connecting", "---"]),
        (.reconnecting(attempt: 2, of: 10), true, ["Stop Reconnecting", "---", "Disconnect", "---"]),
        (.lost(cause: "closed"), true, ["Reconnect", "---", "Disconnect", "---"]),
        (.lost(cause: "closed"), false, ["Reconnect", "---"]),
    ])
    func rowMenuFollowsTheState(_ status: ConnectionDisplayStatus, _ holdsSession: Bool, _ leading: [String]) {
        let entry = Self.entry(status: status, holdsSession: holdsSession)
        let rail = WorkspaceRailViewController()
        let menu = NSMenu()

        rail.populate(menu, for: entry, serverTools: [])

        let close = String(format: String(localized: "Close Connection “%@”"), entry.connection.name)
        #expect(Self.layout(of: menu) == leading + [close])
        let primary = menu.items.first
        #expect(primary?.target === rail)
        #expect(primary?.representedObject as? WorkspaceID == entry.workspace)
    }
}
