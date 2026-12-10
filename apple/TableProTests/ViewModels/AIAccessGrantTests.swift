//
//  AIAccessGrantTests.swift
//  TableProTests
//

import Foundation
import TableProMCP
import TableProSyncTransport
@testable import TablePro
import Testing

@MainActor
struct AIAccessGrantTests {
    private let pool = EphemeralDefaultsPool()
    private let storage: ConnectionStorage
    private let tracker = SyncJournalRecorder()
    private let approvals = AIAccessApprovals()

    init() throws {
        let fileURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-tests")
            .appendingPathComponent("ai-access-\(UUID().uuidString)", isDirectory: true)
            .appendingPathComponent("connections.json")
        try FileManager.default.createDirectory(
            at: fileURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        storage = ConnectionStorage(
            fileURL: fileURL,
            userDefaults: try pool.make().defaults,
            syncJournal: tracker.journal,
            appEvents: AppEvents()
        )
    }

    private func stored() throws -> DatabaseConnection {
        let connection = DatabaseConnection(name: "Shop", safeModeLevel: .alert)
        try #require(storage.saveConnections([connection]))
        tracker.clearDirty(type: .connection)
        return connection
    }

    private func viewModel(holding connection: DatabaseConnection) -> AIChatViewModel {
        let viewModel = AIChatViewModel(services: services())
        viewModel.connection = connection
        return viewModel
    }

    @Test("Allow with Don't Ask Again sets the connection's AI Policy to Always Allow, a user edit that syncs")
    func rememberedAllowWritesThePolicy() throws {
        let connection = try stored()

        viewModel(holding: connection).confirmAIAccess(remember: true)

        #expect(storage.loadConnection(id: connection.id)?.aiPolicy == .alwaysAllow)
        #expect(tracker.dirtyIds(for: .connection).contains(connection.id.uuidString))
        #expect(approvals.isApproved(connection.id))
    }

    @Test("Allow alone lasts until the app quits and writes nothing")
    func plainAllowWritesNothing() throws {
        let connection = try stored()

        viewModel(holding: connection).confirmAIAccess(remember: false)

        #expect(storage.loadConnection(id: connection.id)?.aiPolicy == nil)
        #expect(tracker.dirtyIds(for: .connection).isEmpty)
        #expect(approvals.isApproved(connection.id))
    }

    @Test("Don't Allow with Don't Ask Again sets the policy to Never; Don't Allow alone changes nothing")
    func rememberedDenyWritesNever() throws {
        let connection = try stored()

        viewModel(holding: connection).denyAIAccess(remember: false)
        #expect(storage.loadConnection(id: connection.id)?.aiPolicy == nil)

        viewModel(holding: connection).denyAIAccess(remember: true)
        #expect(storage.loadConnection(id: connection.id)?.aiPolicy == .never)
        #expect(!approvals.isApproved(connection.id))
    }

    @Test("A connection with no saved record keeps the answer in memory only")
    func unsavedConnectionStaysInMemory() {
        let unsaved = DatabaseConnection(name: "Scratch", safeModeLevel: .alert)

        viewModel(holding: unsaved).confirmAIAccess(remember: true)

        #expect(storage.loadConnection(id: unsaved.id) == nil)
        #expect(approvals.isApproved(unsaved.id))
    }

    @Test("The alert names the connection and the provider, and Return approves nothing")
    func promptContent() {
        let content = AIAccessPrompt.content(connectionName: "Shop", providerName: "Shop Model")
        #expect(content.title == "Send Data from “Shop” to “Shop Model”?")
        #expect(content.suppression == "Don't ask again for this connection")
        #expect(content.message.contains("AI Policy") && content.message.contains("syncs"))
        let buttons = content.kind.buttons
        #expect(buttons.map { $0.title } == ["Allow", "Don't Allow"])
        #expect(buttons.allSatisfy { $0.keyEquivalent != "\r" })
        #expect(buttons.last?.keyEquivalent == "\u{1B}")
        #expect(AIAccessPrompt.content(connectionName: "Shop", providerName: nil).title == "Send Data from “Shop” to the AI Provider?")
    }

    @Test("Only a checked box remembers, and a withdrawn alert remembers nothing")
    func answers() {
        #expect(AIAccessPrompt.answer(to: AlertResult(role: .answer(0), suppressed: true, withdrawn: false)) == .allow(remember: true))
        #expect(AIAccessPrompt.answer(to: AlertResult(role: .answer(0), suppressed: false, withdrawn: false)) == .allow(remember: false))
        #expect(AIAccessPrompt.answer(to: AlertResult(role: .cancel, suppressed: true, withdrawn: false)) == .deny(remember: true))
        #expect(AIAccessPrompt.answer(to: AlertResult(role: .cancel, suppressed: true, withdrawn: true)) == .deny(remember: false))
    }

    private func services() -> AppServices {
        let live = AppServices.live
        return AppServices(
            appEvents: live.appEvents,
            appSettings: live.appSettings,
            appSettingsStorage: live.appSettingsStorage,
            connectionStorage: storage,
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
            aiAccessApprovals: approvals,
            groupStorage: live.groupStorage,
            tagStorage: live.tagStorage,
            sshProfileStorage: live.sshProfileStorage,
            credentialProfileStorage: live.credentialProfileStorage,
            featureAccess: live.featureAccess,
            favoritesExpansionState: live.favoritesExpansionState,
            linkedFolderWatcher: live.linkedFolderWatcher,
            queryHistoryManager: live.queryHistoryManager,
            dateFormattingService: live.dateFormattingService,
            copilotService: live.copilotService,
            mcpServerManager: live.mcpServerManager,
            syncJournal: live.syncJournal,
            welcomeRouter: live.welcomeRouter,
            telemetry: live.telemetry
        )
    }
}
