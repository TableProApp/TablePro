import Foundation
@testable import TablePro
import Testing

@MainActor
struct SettingsTitleResolverTests {
    @MainActor
    private final class Switches {
        var isAIEnabled = true
        var isMCPEnabled = true
        var isSignedIn = true
        var offersAppleIntelligence = true
    }

    private let provider = AIProviderConfig(name: "Work Claude")

    private func resolver(_ switches: Switches, providers: [AIProviderConfig] = []) -> SettingsTitleResolver {
        SettingsTitleResolver(sources: SettingsTitleResolver.Sources(
            plugins: { [] },
            rejectedPlugins: { [] },
            providers: { providers },
            isSignedIn: { switches.isSignedIn },
            isAIEnabled: { switches.isAIEnabled },
            isMCPEnabled: { switches.isMCPEnabled },
            changes: { [] },
            offersAppleIntelligence: { switches.offersAppleIntelligence }
        ))
    }

    @Test("With AI on and MCP on, every page and a listed provider are available")
    func everythingAvailableWhenOn() {
        let titles = resolver(Switches(), providers: [provider])

        for page in SettingsPage.allCases {
            #expect(titles.isAvailable(.page(page)), "\(page)")
        }
        #expect(titles.isAvailable(.aiProvider(provider.id)))
        #expect(!titles.isAvailable(.aiProvider(UUID())))
    }

    @Test("With AI off, provider pages and Slash Commands are unavailable")
    func aiPagesFollowTheAISwitch() {
        let switches = Switches()
        switches.isAIEnabled = false
        let titles = resolver(switches, providers: [provider])

        #expect(!titles.isAvailable(.aiProvider(provider.id)))
        #expect(!titles.isAvailable(.page(.slashCommands)))
        #expect(titles.isAvailable(.page(.mcpTokens)))
        #expect(titles.title(for: .aiProvider(provider.id)) == "Work Claude")
    }

    @Test("Search offers a provider page only while AI is on")
    func providerSearchEntriesFollowTheAISwitch() {
        let switches = Switches()
        let titles = resolver(switches, providers: [provider])
        let entry = SettingsSearchEntry(title: "Work Claude", location: SettingsLocation(route: .aiProvider(provider.id)))

        #expect(titles.searchEntries == [entry])

        switches.isAIEnabled = false
        #expect(titles.searchEntries.isEmpty)
    }

    @Test("With the MCP server off, Approved Connections is unavailable and Tokens stays")
    func mcpPagesFollowTheServerSwitch() {
        let switches = Switches()
        switches.isMCPEnabled = false
        let titles = resolver(switches, providers: [provider])

        #expect(!titles.isAvailable(.page(.mcpApprovals)))
        #expect(titles.isAvailable(.page(.mcpTokens)))
        #expect(titles.isAvailable(.page(.slashCommands)))
        #expect(titles.isAvailable(.aiProvider(provider.id)))
    }

    @Test("Devices and Teams follow sign-in, and the other Account pages stay")
    func accountPagesFollowSignIn() {
        let switches = Switches()
        switches.isSignedIn = false
        let titles = resolver(switches)

        #expect(!titles.isAvailable(.page(.accountDevices)))
        #expect(!titles.isAvailable(.page(.accountTeams)))
        #expect(titles.isAvailable(.page(.accountFeatures)))
        #expect(titles.isAvailable(.page(.accountOffline)))

        switches.isSignedIn = true
        #expect(titles.isAvailable(.page(.accountDevices)))
        #expect(titles.isAvailable(.page(.accountTeams)))
    }

    @Test("A team's keys page follows sign-in, lives under Account and is titled by the team")
    func teamKeysPageFollowsSignIn() {
        let switches = Switches()
        let titles = resolver(switches)
        let route = SettingsRoute.team(id: "team_01h455vb4pex5vsknk084sn02q", name: "Acme")

        #expect(titles.isAvailable(route))
        #expect(titles.title(for: route) == "Acme")
        #expect(route.pane == .account)
        #expect(route.defaultTitle == "Acme")

        switches.isSignedIn = false
        #expect(!titles.isAvailable(route))
    }

    @Test("Back skips an Approved Connections entry while the MCP server is off and lands on the AI root")
    func backSkipsMCPPagesWhileTheServerIsOff() {
        let switches = Switches()
        let titles = resolver(switches)
        let model = SettingsNavigationModel(initial: .root(.ai), isRouteAvailable: { titles.isAvailable($0) })
        #expect(model.push(.page(.mcpApprovals), in: .ai))
        model.select(.general)

        switches.isMCPEnabled = false
        model.goBack()

        #expect(model.location == .root(.ai))
    }

    @Test("A link to a provider page while AI is off opens the AI root")
    func providerLinkWithAIOffOpensTheRoot() {
        let switches = Switches()
        switches.isAIEnabled = false
        let titles = resolver(switches, providers: [provider])
        let model = SettingsNavigationModel(initial: .root(.general), isRouteAvailable: { titles.isAvailable($0) })

        model.open(SettingsLocation(route: .aiProvider(provider.id)), recordsHistory: true)

        #expect(model.location == .root(.ai))
    }

    @Test("Rows the AI pane hides while AI or the MCP server is off are hidden from search, and only those")
    func hiddenRowsFollowTheSwitches() {
        let switches = Switches()
        let titles = resolver(switches)
        #expect(titles.hiddenRows.isEmpty)

        switches.isMCPEnabled = false
        #expect(titles.hiddenRows == SettingsRow.mcpGated)
        #expect(!titles.hiddenRows.contains(SettingsRow.mcpServer.id))

        switches.isAIEnabled = false
        #expect(titles.hiddenRows == SettingsRow.mcpGated.union(SettingsRow.aiGated))
        #expect(!titles.hiddenRows.contains(SettingsRow.defaultAIPolicy.id))
        #expect(!titles.hiddenRows.contains(SettingsRow.aiEnabled.id))
    }

    @Test("The Apple Intelligence switch is hidden from search on a Mac the pane does not offer it on")
    func appleIntelligenceRowFollowsItsOffer() {
        let switches = Switches()
        let titles = resolver(switches)
        switches.offersAppleIntelligence = false
        #expect(titles.hiddenRows == [SettingsRow.appleIntelligence.id])
    }

    @Test("Apple Intelligence is offered while it is in use or once this Mac could run it")
    func appleIntelligenceOffer() {
        #expect(!AppleIntelligenceAvailability.isOffered(nil, inUse: false))
        #expect(!AppleIntelligenceAvailability.isOffered(.unavailable(.requiresNewerMacOS), inUse: false))
        #expect(!AppleIntelligenceAvailability.isOffered(.unavailable(.deviceNotEligible), inUse: false))
        #expect(AppleIntelligenceAvailability.isOffered(.unavailable(.deviceNotEligible), inUse: true))
        #expect(AppleIntelligenceAvailability.isOffered(.unavailable(.appleIntelligenceNotEnabled), inUse: false))
        #expect(AppleIntelligenceAvailability.isOffered(.unavailable(.modelNotReady), inUse: false))
        #expect(AppleIntelligenceAvailability.isOffered(.available, inUse: false))
    }

    @Test("A link to Approved Connections while the MCP server is off opens the AI pane on the MCP server switch")
    func unavailableGatedPageLandsOnItsSwitch() throws {
        let switches = Switches()
        switches.isMCPEnabled = false
        let titles = resolver(switches)
        let model = SettingsNavigationModel(initial: .root(.general), isRouteAvailable: { titles.isAvailable($0) })

        model.open(SettingsLocation(page: .mcpApprovals), recordsHistory: true)
        #expect(model.location == .root(.ai))
        #expect(model.rowReveal.pending?.row == SettingsRow.mcpServer.id)

        model.open(SettingsLocation(page: .mcpTokens), recordsHistory: true)
        #expect(model.location == SettingsLocation(page: .mcpTokens))
        #expect(model.rowReveal.pending == nil)

        let legacy = SettingsLocation(urlPathSegments: ["mcp", "approvals"])
        model.open(try #require(legacy), recordsHistory: true)
        #expect(model.location == .root(.ai))
        #expect(model.rowReveal.pending?.row == SettingsRow.mcpServer.id)

        switches.isAIEnabled = false
        model.open(SettingsLocation(page: .slashCommands), recordsHistory: true)
        #expect(model.rowReveal.pending?.row == SettingsRow.aiEnabled.id)
    }

    @Test("A vault's page follows a rename, keeps its name while nothing says otherwise, and needs a sign-in")
    func vaultPage() {
        var sources = SettingsTitleResolver.Sources(
            plugins: { [] }, rejectedPlugins: { [] }, providers: { [] }, isSignedIn: { true },
            isAIEnabled: { true }, isMCPEnabled: { true }, changes: { [] }
        )
        let route = SettingsRoute.vault(id: "v1", name: "Production", team: VaultTeam(id: "t1", name: "Acme"))
        #expect(SettingsTitleResolver(sources: sources).title(for: route) == "Production")
        #expect(SettingsTitleResolver(sources: sources).isAvailable(route))

        sources.vaultName = { vault, team in vault == "v1" && team == "t1" ? "Prod EU" : nil }
        sources.isSignedIn = { false }
        #expect(SettingsTitleResolver(sources: sources).title(for: route) == "Prod EU")
        #expect(!SettingsTitleResolver(sources: sources).isAvailable(route))
    }
}
