import AppKit
import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProPluginKit
import TableProSyncTransport
import TableProTestSupport
import Testing

@MainActor
final class WelcomeLibraryFixture {
    let viewModel: WelcomeViewModel
    let tags: [ConnectionTag]
    let projects: ProjectStorage
    let scope: ConnectionScope
    private let suite: EphemeralDefaults
    private let directory: URL

    // Alpha carries "prod" and "eu-west", Beta "prod", Gamma nothing; "unused" is on no connection.
    init() throws {
        suite = try EphemeralDefaults()
        let defaults = suite.defaults
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-tests")
            .appendingPathComponent("welcome-library-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let events = AppEvents()
        let tracker = SyncJournalRecorder()
        let connectionStorage = ConnectionStorage(
            fileURL: directory.appendingPathComponent("connections.json"),
            userDefaults: defaults,
            syncJournal: tracker.journal
        )
        let groupStorage = GroupStorage(syncJournal: tracker.journal, connectionStorage: connectionStorage)
        let tagStorage = TagStorage(syncJournal: tracker.journal, connectionStorage: connectionStorage, appEvents: events)
        let prod = ConnectionTag(name: "prod", color: .red)
        let euWest = ConnectionTag(name: "eu-west", color: .blue)
        let unused = ConnectionTag(name: "unused-prod", color: .gray)
        for tag in [prod, euWest, unused] {
            try tagStorage.addTag(tag)
        }
        tags = [prod, euWest, unused]

        var alpha = DatabaseConnection(name: "Alpha", type: .mysql, sortOrder: 0)
        alpha.tagIds = [prod.id, euWest.id]
        var beta = DatabaseConnection(name: "Beta", type: .postgresql, sortOrder: 1)
        beta.tagIds = [prod.id]
        let gamma = DatabaseConnection(name: "Gamma", type: .mysql, sortOrder: 2)
        #expect(connectionStorage.saveConnections([alpha, beta, gamma]))

        let projects = ProjectStorage(
            syncJournal: tracker.journal,
            connectionStorage: connectionStorage,
            groupStorage: groupStorage,
            appEvents: events
        )
        self.projects = projects
        let scope = ConnectionScope(
            userDefaults: defaults,
            connectionStorage: connectionStorage,
            groupStorage: groupStorage,
            projectStorage: projects,
            appEvents: events
        )
        self.scope = scope

        let live = AppServices.live
        var services = AppServices(
            appEvents: events,
            appSettings: live.appSettings,
            appSettingsStorage: AppSettingsStorage(userDefaults: defaults),
            connectionStorage: connectionStorage,
            databaseManager: live.databaseManager,
            pluginManager: live.pluginManager,
            schemaService: live.schemaService,
            schemaRefreshService: live.schemaRefreshService,
            schemaProviderRegistry: live.schemaProviderRegistry,
            catalogChangeService: live.catalogChangeService,
            sqlFavoriteManager: live.sqlFavoriteManager,
            favoriteTablesStorage: live.favoriteTablesStorage,
            favoriteDatabasesStorage: live.favoriteDatabasesStorage,
            tableFolderStorage: live.tableFolderStorage,
            aiChatStorage: live.aiChatStorage,
            aiKeyStorage: live.aiKeyStorage,
            aiAccessApprovals: live.aiAccessApprovals,
            groupStorage: groupStorage,
            tagStorage: tagStorage,
            sshProfileStorage: live.sshProfileStorage,
            credentialProfileStorage: live.credentialProfileStorage,
            featureAccess: live.featureAccess,
            favoritesExpansionState: live.favoritesExpansionState,
            linkedFolderWatcher: live.linkedFolderWatcher,
            queryHistoryManager: live.queryHistoryManager,
            dateFormattingService: live.dateFormattingService,
            copilotService: live.copilotService,
            mcpServerManager: live.mcpServerManager,
            syncJournal: tracker.journal,
            welcomeRouter: WelcomeRouter(),
            telemetry: live.telemetry
        )
        services.projectStorage = projects
        viewModel = WelcomeViewModel(
            services: services,
            importableAppDetector: { false },
            groupExpansionStore: WelcomeGroupExpansionStore(defaults: defaults),
            recentConnections: RecentConnectionsStore(defaults: defaults, appEvents: events),
            listPreferences: ConnectionListPreferences(defaults: defaults, connectionStorage: connectionStorage, appEvents: events),
            scope: scope
        )
        viewModel.loadConnections()
    }

    var prod: ConnectionTag { tags[0] }
    var euWest: ConnectionTag { tags[1] }
    var unused: ConnectionTag { tags[2] }

    isolated deinit {
        try? FileManager.default.removeItem(at: directory)
    }
}
