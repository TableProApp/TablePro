//
//  WindowTitleResolverWindowTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct WindowTitleResolverWindowTests {
    private static func connection(name: String = "Prod DB") -> DatabaseConnection {
        DatabaseConnection(
            name: name,
            host: "db.internal",
            port: 5_432,
            database: "shop",
            username: "postgres",
            type: .postgresql
        )
    }

    private static let nonContentPanes: [ConnectionWindowPane] = [
        .connecting,
        .empty,
        .unavailable(.notConnected),
        .unavailable(.cancelled),
        .unavailable(.disconnected(nil)),
        .unavailable(.failed(ConnectionFailureInfo(message: "refused"))),
        .unavailable(.actionRequired(ConnectionFailureInfo(message: "missing"), .installPlugin)),
    ]

    @Test("A window that is not showing content is named after its connection, never a tab")
    func nonContentPanesUseTheConnectionName() {
        let connection = Self.connection()

        for pane in Self.nonContentPanes {
            let resolved = WindowTitleResolver.resolveWindow(
                pane: pane,
                                connection: connection,
                databaseName: "shop",
                tab: nil,
                hasTabs: false,
                queryLanguageName: "PostgreSQL"
            )

            #expect(resolved.title == "Prod DB")
            #expect(resolved.subtitle.isEmpty)
            #expect(resolved.title != WindowTitleResolver.fallbackTitle)
        }
    }

    @Test("Restored tabs do not leak into the name of a window that is still connecting")
    func connectingIgnoresRestoredTabs() {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .connecting,
            connection: Self.connection(),
            databaseName: "shop",
            tab: nil,
            hasTabs: true,
            queryLanguageName: "PostgreSQL"
        )

        #expect(resolved.title == "Prod DB")
        #expect(resolved.subtitle.isEmpty)
    }

    @Test("A content window with no tabs is named after its connection and carries no subtitle")
    func emptyContentWindowHasNoSubtitle() {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .content,
            connection: Self.connection(),
            databaseName: "shop",
            tab: nil,
            hasTabs: false,
            queryLanguageName: "PostgreSQL"
        )

        #expect(resolved.title == "Prod DB")
        #expect(resolved.subtitle.isEmpty)
    }

    @Test("The subtitle never repeats the title")
    func subtitleNeverRepeatsTitle() {
        let connection = Self.connection(name: "shop")

        for pane in Self.nonContentPanes + [.content] {
            let resolved = WindowTitleResolver.resolveWindow(
                pane: pane,
                                connection: connection,
                databaseName: "shop",
                tab: nil,
                hasTabs: false,
                queryLanguageName: "PostgreSQL"
            )

            #expect(resolved.subtitle != resolved.title)
        }
    }

    @Test("A connection with no name still produces a usable window name")
    func blankConnectionNameFallsBack() {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .connecting,
            connection: Self.connection(name: "   "),
            databaseName: "shop",
            tab: nil,
            hasTabs: false,
            queryLanguageName: nil
        )

        #expect(!resolved.title.isBlank)
        #expect(resolved.title == WindowTitleResolver.fallbackTitle)
    }

    @Test("A window with no connection at all still produces a usable name")
    func missingConnectionFallsBack() {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .empty,
            connection: nil,
            databaseName: "shop",
            tab: nil,
            hasTabs: false,
            queryLanguageName: nil
        )

        #expect(resolved.title == WindowTitleResolver.fallbackTitle)
        #expect(resolved.subtitle.isEmpty)
    }

    @Test("A tab a user named themselves survives, whatever it ends with")
    func userNamedTabSurvives() {
        let connection = Self.connection()
        var tab = QueryTab(id: UUID(), title: "Weekly Query", query: "SELECT 1", tabType: .query)
        tab.tableContext.databaseName = "shop"

        let resolved = WindowTitleResolver.resolveWindow(
            pane: .content,
            connection: connection,
            databaseName: "shop",
            tab: tab,
            hasTabs: true,
            queryLanguageName: "PostgreSQL"
        )

        #expect(resolved.title == "Weekly Query")
    }

    @Test("A tab's window names the connection and its database in the subtitle")
    func tabWindowSubtitleNamesTheConnection() {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .content,
            connection: Self.connection(),
            databaseName: "orders_archive",
            tab: Self.tableTab(),
            hasTabs: true,
            queryLanguageName: "PostgreSQL"
        )

        #expect(resolved.title == "orders")
        #expect(resolved.subtitle == "Prod DB, orders_archive")
    }

    @Test("Where the toolbar's activity area names the database, the subtitle names only the connection")
    func toolbarDatabaseLeavesTheSubtitle() {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .content,
            connection: Self.connection(),
            databaseName: "orders_archive",
            toolbarNamesDatabase: true,
            tab: Self.tableTab(),
            hasTabs: true,
            queryLanguageName: "PostgreSQL"
        )

        #expect(resolved.title == "orders")
        #expect(resolved.subtitle == "Prod DB")
    }

    @Test("An engine with no database to name leaves the connection alone in the subtitle", arguments: [nil, "", "  "])
    func subtitleWithoutADatabase(databaseName: String?) {
        #expect(WindowTitleResolver.subtitle(connectionName: "Local file", databaseName: databaseName) == "Local file")
        #expect(WindowTitleResolver.subtitle(connectionName: " ", databaseName: "main").isEmpty)
    }

    // MARK: - Terminal

    @Test("A local shell's window names its folder or shell, and a client's still names the connection", arguments: [
        ("~/Projects", "~/Projects"), ("zsh", ""), (nil, "Prod DB, shop"),
    ] as [(String?, String)])
    func terminalSubtitle(place: String?, subtitle: String) {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .content,
            connection: Self.connection(),
            databaseName: "shop",
            tab: QueryTab(title: "zsh", tabType: .terminal),
            hasTabs: true,
            queryLanguageName: "PostgreSQL",
            terminalPlace: place
        )
        #expect(resolved.title == "zsh")
        #expect(resolved.subtitle == subtitle)
    }

    @Test("A shell's place never names another kind of tab")
    func placeIsTheTerminalTabsOnly() {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .content,
            connection: Self.connection(),
            databaseName: "shop",
            tab: Self.fileTab(),
            hasTabs: true,
            queryLanguageName: "PostgreSQL",
            terminalPlace: "~/Projects"
        )
        #expect(resolved.subtitle == "Prod DB, shop")
    }

    // MARK: - Proxy icon

    @Test("The file behind the named tab is the window's proxy icon")
    func fileTabSetsTheProxyIcon() {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .content,
            connection: Self.connection(),
            databaseName: "shop",
            tab: Self.fileTab(),
            hasTabs: true,
            queryLanguageName: "PostgreSQL"
        )

        #expect(resolved.representedURL == Self.fileURL)
    }

    @Test("A window that is not showing content has no proxy icon")
    func nonContentPanesHaveNoProxyIcon() {
        for pane in Self.nonContentPanes {
            let resolved = WindowTitleResolver.resolveWindow(
                pane: pane,
                                connection: Self.connection(),
                databaseName: "shop",
                tab: Self.fileTab(),
                hasTabs: true,
                queryLanguageName: "PostgreSQL"
            )

            #expect(resolved.representedURL == nil, "\(pane)")
        }
    }

    private static let fileURL = URL(fileURLWithPath: "/tmp/orders.sql")

    private static func fileTab() -> QueryTab {
        var tab = QueryTab(id: UUID(), title: "orders.sql", query: "SELECT 1", tabType: .query)
        tab.content.sourceFileURL = fileURL
        return tab
    }

    private static func tableTab() -> QueryTab {
        var tab = QueryTab(id: UUID(), title: "orders", query: "SELECT * FROM orders", tabType: .table)
        tab.tableContext.tableName = "orders"
        return tab
    }
}
