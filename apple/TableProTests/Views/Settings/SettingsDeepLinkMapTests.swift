import Foundation
@testable import TablePro
import Testing

// Every pane id and page path a shipped build published, and where it opens now. A link in another app or an old
// doc keeps working after a pane folds into another one.
struct SettingsDeepLinkMapTests {
    private static let shippedPanes: [(path: String, opens: SettingsLocation)] = [
        ("general", .root(.general)),
        ("sidebar", SettingsLocation(pane: .general, anchor: SettingsRow.showConnections.id)),
        ("connections", .root(.connections)),
        ("appearance", .root(.appearance)),
        ("editor", .root(.editor)),
        ("data", .root(.data)),
        ("keyboard", .root(.keyboard)),
        ("profiles", SettingsLocation(pane: .connections, anchor: SettingsRow.drill(.credentialProfiles).id)),
        ("notifications", .root(.notifications)),
        ("ai", .root(.ai)),
        ("mcp", SettingsLocation(pane: .ai, anchor: SettingsRow.mcpServer.id)),
        ("plugins", .root(.plugins)),
        ("sync", .root(.sync)),
        ("license", .root(.account)),
    ]

    private static let shippedPages: [(path: String, opens: SettingsPage)] = [
        ("general/software-update", .softwareUpdate),
        ("general/command-line-tool", .commandLineTool),
        ("appearance/themes", .manageThemes),
        ("connections/linked-folders", .linkedFolders),
        ("connections/trusted-links", .trustedLinks),
        ("editor/sql-formatting", .sqlFormatting),
        ("data/filters", .filters),
        ("data/query-history", .queryHistory),
        ("data/data-rewind", .dataRewind),
        ("ai/slash-commands", .slashCommands),
        ("mcp/approvals", .mcpApprovals),
        ("mcp/tokens", .mcpTokens),
        ("license/features", .accountFeatures),
        ("license/devices", .accountDevices),
        ("license/teams", .accountTeams),
        ("license/encryption", .accountEncryption),
        ("license/offline", .accountOffline),
    ]

    private func location(_ path: String) -> SettingsLocation? {
        SettingsLocation(urlPathSegments: path.split(separator: "/").map(String.init))
    }

    @Test("Every shipped pane id opens its new home", arguments: SettingsDeepLinkMapTests.shippedPanes.map(\.path))
    func shippedPaneIdOpensItsNewHome(path: String) throws {
        let expected = try #require(Self.shippedPanes.first { $0.path == path }?.opens)
        #expect(location(path) == expected)
    }

    @Test("Every shipped page path opens its page", arguments: SettingsDeepLinkMapTests.shippedPages.map(\.path))
    func shippedPagePathOpensItsPage(path: String) throws {
        let page = try #require(Self.shippedPages.first { $0.path == path }?.opens)
        #expect(location(path) == SettingsLocation(page: page))
    }

    @Test("A folded pane's landing row sits on the root of the pane it folded into")
    func landingRowsSitOnTheirPaneRoot() {
        for (identifier, alias) in SettingsPane.urlAliases {
            guard let anchor = alias.anchor else { continue }
            #expect(SettingsRow.row(for: anchor)?.location == .root(alias.pane), "\(identifier)")
        }
    }

    @Test("An unknown page under a folded pane lands where the pane does")
    func unknownPageUnderAFoldedPane() {
        #expect(location("mcp/authentication") == SettingsLocation(pane: .ai, anchor: SettingsRow.mcpServer.id))
        #expect(location("sidebar/tabs") == SettingsLocation(pane: .general, anchor: SettingsRow.showConnections.id))
        #expect(location("license/nope") == .root(.account))
    }

    @Test("A stored pane of an earlier build opens the pane it folded into")
    func storedPaneMigrates() {
        #expect(SettingsPane(storedValue: "sidebar") == .general)
        #expect(SettingsPane(storedValue: "profiles") == .connections)
        #expect(SettingsPane(storedValue: "mcp") == .ai)
        #expect(SettingsPane(storedValue: "nope") == nil)
        for pane in SettingsPane.allCases {
            #expect(SettingsPane(storedValue: pane.rawValue) == pane)
        }
    }

    @Test("An anchor stays only on the page that holds its row")
    func anchorIsValidatedAgainstItsRow() {
        #expect(SettingsLocation(pane: .general, anchor: SettingsRow.showConnections.id).anchor == SettingsRow.showConnections.id)
        #expect(SettingsLocation(pane: .editor, anchor: SettingsRow.showConnections.id).anchor == nil)
        #expect(SettingsLocation(page: .filters, anchor: SettingsRow.showConnections.id).anchor == nil)
        #expect(SettingsLocation(row: .filterDefaultColumn) == SettingsLocation(page: .filters, anchor: SettingsRow.filterDefaultColumn.id))
    }
}
