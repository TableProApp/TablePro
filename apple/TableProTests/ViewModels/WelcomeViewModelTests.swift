import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProImport
import TableProPluginKit
import TableProSyncTransport
import TableProTestSupport
import Testing

@MainActor
final class WelcomeViewModelTests {
    private var suite: EphemeralDefaults!
    private var syncSuite: EphemeralDefaults!
    private var defaults: UserDefaults!
    private var syncDefaults: UserDefaults!
    private var connectionFileURL: URL!
    private var groupStorage: GroupStorage!
    private var connectionStorage: ConnectionStorage!
    private var welcomeRouter: WelcomeRouter!
    private var recents: RecentConnectionsStore!
    private var preferences: ConnectionListPreferences!
    private var viewModel: WelcomeViewModel!

    init() throws {
        let unique = UUID().uuidString
        suite = try EphemeralDefaults()
        syncSuite = try EphemeralDefaults()
        defaults = suite.defaults
        syncDefaults = syncSuite.defaults
        let tracker = SyncJournalRecorder()
        connectionFileURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-tests")
            .appendingPathComponent("welcome-\(unique)", isDirectory: true)
            .appendingPathComponent("connections.json")
        try? FileManager.default.createDirectory(
            at: connectionFileURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        let connectionStorage = ConnectionStorage(
            fileURL: connectionFileURL,
            userDefaults: defaults,
            syncJournal: tracker.journal
        )
        self.connectionStorage = connectionStorage
        // The parameter is an @escaping @autoclosure: `self.connectionStorage` would capture self.
        groupStorage = GroupStorage(
            syncJournal: tracker.journal,
            connectionStorage: connectionStorage
        )
        welcomeRouter = WelcomeRouter()
        recents = RecentConnectionsStore(defaults: defaults, appEvents: AppEvents())
        preferences = ConnectionListPreferences(defaults: defaults, connectionStorage: connectionStorage, appEvents: AppEvents())
        viewModel = makeViewModel()
    }

    private func makeViewModel(
        importableAppDetector: @escaping @MainActor () async -> Bool = { false },
        pluginManager: PluginManager = AppServices.live.pluginManager
    ) -> WelcomeViewModel {
        WelcomeViewModel(
            services: makeServices(pluginManager: pluginManager),
            importableAppDetector: importableAppDetector,
            groupExpansionStore: WelcomeGroupExpansionStore(defaults: defaults),
            recentConnections: recents,
            listPreferences: preferences
        )
    }

    isolated deinit {
        try? FileManager.default.removeItem(at: connectionFileURL.deletingLastPathComponent())
    }

    private func makeServices(pluginManager: PluginManager) -> AppServices {
        let live = AppServices.live
        return AppServices(
            appEvents: live.appEvents,
            appSettings: live.appSettings,
            appSettingsStorage: AppSettingsStorage(userDefaults: defaults),
            connectionStorage: connectionStorage,
            databaseManager: live.databaseManager,
            pluginManager: pluginManager,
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
            welcomeRouter: welcomeRouter,
            telemetry: live.telemetry
        )
    }

    private func save(_ connections: [DatabaseConnection]) {
        #expect(connectionStorage.saveConnections(connections))
    }

    private func groupIds(in outline: LibraryOutline) -> [UUID] {
        func walk(_ nodes: [LibraryNode]) -> [UUID] {
            nodes.flatMap { node -> [UUID] in
                guard case .group(let id, let children, _) = node else { return [] }
                return [id] + walk(children)
            }
        }
        return walk(outline.section(.connections)?.nodes ?? [])
    }

    // MARK: - Groups

    @Test func testCreateGroupShowsImmediatelyInTheOutline() throws {
        #expect(groupIds(in: viewModel.outline).isEmpty)

        try viewModel.createGroup(name: "Production", color: .red, iconName: nil, parentId: nil, moving: [])

        let created = try #require(groupStorage.loadGroups().first { $0.name == "Production" })
        #expect(groupIds(in: viewModel.outline).contains(created.id))
        #expect(viewModel.expandedGroupIds.contains(created.id))
    }

    @Test func testCreateSubgroupExpandsParentAndChild() throws {
        try viewModel.createGroup(name: "Parent", color: .none, iconName: nil, parentId: nil, moving: [])
        let parentId = try #require(groupStorage.loadGroups().first { $0.name == "Parent" }?.id)

        try viewModel.createGroup(name: "Child", color: .none, iconName: nil, parentId: parentId, moving: [])
        let childId = try #require(groupStorage.loadGroups().first { $0.name == "Child" }?.id)

        #expect(groupIds(in: viewModel.outline).contains(parentId))
        #expect(groupIds(in: viewModel.outline).contains(childId))
        #expect(viewModel.expandedGroupIds.contains(parentId))
        #expect(viewModel.expandedGroupIds.contains(childId))
    }

    @Test func testCreateDuplicateNameReportsWhyAndAddsNoSecondNode() throws {
        try viewModel.createGroup(name: "Staging", color: .orange, iconName: nil, parentId: nil, moving: [])

        let error = #expect(throws: (any Error).self) {
            try viewModel.createGroup(name: "staging", color: .blue, iconName: nil, parentId: nil, moving: [])
        }
        #expect(error as? GroupStorageError == .duplicateName("staging"))

        #expect(groupIds(in: viewModel.outline).count == 1)
    }

    @Test func testAConnectionThisBuildCannotReadKeepsItsRecentAndFavoriteSlot() throws {
        var kept = DatabaseConnection(name: "Kept", type: .mysql)
        kept.isFavorite = true
        let unreadableId = UUID()
        let keptJSON = try String(decoding: JSONEncoder().encode(StoredConnection(from: kept)), as: UTF8.self)
        try Data(#"[\#(keptJSON),{"id":"\#(unreadableId.uuidString)","name":"From a newer build"}]"#.utf8)
            .write(to: connectionFileURL)
        connectionStorage.invalidateCache()
        recents.record(kept.id)
        recents.record(unreadableId)
        preferences.setFavoritesOrder([unreadableId, kept.id])

        viewModel.loadConnections()

        #expect(connectionStorage.unreadableConnectionIds == [unreadableId])
        #expect(Set(recents.lastConnected.keys) == [kept.id, unreadableId])
        #expect(preferences.favoritesOrder == [unreadableId, kept.id])
    }

    @Test func testALibraryThatFailedToLoadKeepsRecentsAndFavoritesOrder() throws {
        let id = UUID()
        try Data("not json".utf8).write(to: connectionFileURL)
        connectionStorage.invalidateCache()
        recents.record(id)
        preferences.setFavoritesOrder([id])

        viewModel.loadConnections()

        #expect(connectionStorage.lastLoadFailed)
        #expect(preferences.favoritesOrder == [id])
        #expect(recents.lastConnected[id] != nil)
    }

    @Test func testALibraryThatFailedToLoadShowsWhyInsteadOfTheFirstRun() throws {
        try Data("not json".utf8).write(to: connectionFileURL)
        connectionStorage.invalidateCache()

        viewModel.loadConnections()

        #expect(viewModel.libraryReadFailure == .legacyFileUnreadable)
        #expect(viewModel.listState == .unreadable)
        #expect(viewModel.libraryFileToReveal.standardizedFileURL == connectionFileURL.standardizedFileURL)

        try FileManager.default.removeItem(at: connectionFileURL)
        viewModel.retryLibraryRead()

        #expect(viewModel.libraryReadFailure == nil)
        #expect(viewModel.listState == .firstRun)
    }

    @Test func testANewGroupTakesTheConnectionsItWasRequestedFor() throws {
        let prod = DatabaseConnection(name: "Prod", type: .mysql)
        save([prod])
        viewModel.loadConnections()

        viewModel.requestNewGroup(parentId: nil, movingConnectionIds: [prod.id])
        guard case .newGroup(let request) = viewModel.activeSheet else {
            Issue.record("Move to Group > New Group must open the new group sheet")
            return
        }
        try viewModel.createGroup(name: "Acme", color: .none, iconName: nil, parentId: nil, moving: request.movingConnectionIds)

        let group = try #require(groupStorage.loadGroups().first)
        #expect(connectionStorage.loadConnection(id: prod.id)?.groupId == group.id)
    }

    @Test func testACancelledMoveToNewGroupIsNotReplayedByALaterSubgroup() throws {
        let archive = ConnectionGroup(name: "Archive")
        try groupStorage.addGroup(archive)
        let prod = DatabaseConnection(name: "Prod", type: .mysql)
        save([prod])
        viewModel.loadConnections()

        viewModel.requestNewGroup(parentId: nil, movingConnectionIds: [prod.id])
        viewModel.activeSheet = nil
        viewModel.perform(.newSubgroup(archive.id))
        guard case .newGroup(let request) = viewModel.activeSheet else {
            Issue.record("New Subgroup must open the new group sheet")
            return
        }
        try viewModel.createGroup(
            name: "2024",
            color: .none,
            iconName: nil,
            parentId: request.parentId,
            moving: request.movingConnectionIds
        )

        #expect(connectionStorage.loadConnection(id: prod.id)?.groupId == nil)
    }

    @Test func testRenamingAGroupToASiblingsNameReportsWhy() throws {
        try viewModel.createGroup(name: "Production", color: .none, iconName: nil, parentId: nil, moving: [])
        try viewModel.createGroup(name: "Staging", color: .none, iconName: nil, parentId: nil, moving: [])
        let staging = try #require(groupStorage.loadGroups().first { $0.name == "Staging" })

        viewModel.commitRename(.group(staging.id), to: "production")

        #expect(viewModel.libraryErrorMessage != nil)
        #expect(groupStorage.group(for: staging.id)?.name == "Staging")
    }

    @Test func testANewGroupKeepsTheIconItWasCreatedWith() throws {
        try viewModel.createGroup(name: "Production", color: .red, iconName: "server.rack", parentId: nil, moving: [])

        #expect(groupStorage.loadGroups().first?.iconName == "server.rack")
    }

    @Test func testEditGroupOpensTheEditSheetForThatGroup() throws {
        let group = ConnectionGroup(name: "Production", iconName: "server.rack")
        try groupStorage.addGroup(group)
        viewModel.loadConnections()

        viewModel.perform(.editGroup(group.id))

        guard case .editGroup(let editing) = viewModel.activeSheet else {
            Issue.record("Edit Group… must open the group editor")
            return
        }
        #expect(editing.id == group.id)
        #expect(editing.iconName == "server.rack")
    }

    @Test func testEditGroupForAGroupThatIsGoneOpensNothing() {
        viewModel.loadConnections()

        viewModel.requestEditGroup(UUID())

        #expect(viewModel.activeSheet == nil)
    }

    @Test func testSavingAGroupEditMovesItAndShowsItUnderItsNewParent() throws {
        let clients = ConnectionGroup(name: "Clients")
        let acme = ConnectionGroup(name: "Acme")
        try groupStorage.addGroup(clients)
        try groupStorage.addGroup(acme)
        viewModel.loadConnections()
        viewModel.expandedGroupIds = []

        try viewModel.saveGroup(
            id: acme.id,
            from: ConnectionGroupFields(acme),
            to: ConnectionGroupFields(name: "Acme Corp", color: .blue, iconName: "building.2", parentId: clients.id)
        )

        let saved = try #require(groupStorage.group(for: acme.id))
        #expect(saved.name == "Acme Corp")
        #expect(saved.color == .blue)
        #expect(saved.iconName == "building.2")
        #expect(saved.parentId == clients.id)
        #expect(viewModel.expandedGroupIds.contains(clients.id))
        #expect(viewModel.groupsById[acme.id]?.name == "Acme Corp")
    }

    @Test func testSavingAGroupEditUnderItsOwnSubgroupReportsWhyAndChangesNothing() throws {
        let parent = ConnectionGroup(name: "Parent")
        let child = ConnectionGroup(name: "Child", parentId: parent.id)
        try groupStorage.addGroup(parent)
        try groupStorage.addGroup(child)
        viewModel.loadConnections()

        let error = #expect(throws: (any Error).self) {
            try viewModel.saveGroup(
                id: parent.id,
                from: ConnectionGroupFields(parent),
                to: ConnectionGroupFields(name: "Renamed", parentId: child.id)
            )
        }
        #expect(error as? GroupStorageError == .wouldCreateCycle)
        #expect(groupStorage.group(for: parent.id)?.name == "Parent")
        #expect(groupStorage.group(for: parent.id)?.parentId == nil)
    }

    // MARK: - List State

    @Test func testAnEmptyStoreOpensOnTheFirstRunState() {
        viewModel.loadConnections()

        #expect(viewModel.listState == .firstRun)
        #expect(!viewModel.isSearchAvailable)
    }

    @Test func testASavedConnectionReplacesTheFirstRunState() {
        save([DatabaseConnection(name: "Local", type: .postgresql, sortOrder: 0)])
        viewModel.loadConnections()

        #expect(viewModel.listState == .content)
        #expect(viewModel.isSearchAvailable)
    }

    @Test func testASearchMissIsReportedWhenAFavoriteIsStored() {
        var favorite = DatabaseConnection(name: "Alpha", type: .mysql, sortOrder: 0)
        favorite.isFavorite = true
        save([favorite])
        viewModel.loadConnections()

        viewModel.searchText = "zzz"

        #expect(viewModel.listState == .noSearchMatch("zzz"))
    }

    @Test func testATagFilterThatHidesEveryConnectionIsAFilterMiss() {
        let first = UUID()
        let second = UUID()
        var alpha = DatabaseConnection(name: "Alpha", type: .mysql, sortOrder: 0)
        alpha.tagIds = [first]
        var beta = DatabaseConnection(name: "Beta", type: .mysql, sortOrder: 1)
        beta.tagIds = [second]
        save([alpha, beta])
        viewModel.loadConnections()

        viewModel.tagMatch = .all
        viewModel.tagFilterIds = [first, second]

        #expect(viewModel.listState == .noFilterMatch)
    }

    @Test func testExcludingFromSyncAsksFirst() throws {
        let prod = DatabaseConnection(name: "Prod", type: .postgresql)
        save([prod])
        viewModel.loadConnections()

        viewModel.perform(.setIncludedInSync([prod.id], false))

        #expect(viewModel.showExcludeFromSyncConfirmation)
        #expect(viewModel.connectionsToExcludeFromSync.map(\.id) == [prod.id])
        #expect(try #require(connectionStorage.loadConnection(id: prod.id)).localOnly == false)
    }

    @Test func testConfirmingExcludeFromSyncMarksTheConnectionLocalOnly() throws {
        let prod = DatabaseConnection(name: "Prod", type: .postgresql)
        save([prod])
        viewModel.loadConnections()
        viewModel.perform(.setIncludedInSync([prod.id], false))

        viewModel.confirmExcludeFromSync()

        #expect(viewModel.connectionsToExcludeFromSync.isEmpty)
        #expect(try #require(connectionStorage.loadConnection(id: prod.id)).localOnly)
    }

    @Test func testIncludingInSyncNeedsNoConfirmation() throws {
        var prod = DatabaseConnection(name: "Prod", type: .postgresql)
        prod.localOnly = true
        save([prod])
        viewModel.loadConnections()

        viewModel.perform(.setIncludedInSync([prod.id], true))

        #expect(!viewModel.showExcludeFromSyncConfirmation)
        #expect(try #require(connectionStorage.loadConnection(id: prod.id)).localOnly == false)
    }

    @Test func testDeletingTheLastConnectionClearsTheSearchItCanNoLongerRun() {
        let only = DatabaseConnection(name: "Only", type: .mysql, sortOrder: 0)
        save([only])
        viewModel.loadConnections()
        viewModel.searchText = "On"

        viewModel.connectionsToDelete = [only]
        viewModel.deleteSelectedConnections()

        #expect(viewModel.searchText == "")
        #expect(viewModel.listState == .firstRun)
    }

    @Test func testTheImportOfferFollowsTheLaunchProbe() async {
        let offering = makeViewModel(importableAppDetector: { true })

        offering.setUp()
        await offering.refreshImportableApp().value
        await viewModel.refreshImportableApp().value

        #expect(offering.hasImportableApp)
        #expect(!viewModel.hasImportableApp)
    }

    @Test func testRefreshingTheImportOfferPicksUpANewlyInstalledApp() async {
        let installed = InstalledAppFlag()
        let offering = makeViewModel(importableAppDetector: { installed.value })
        await offering.refreshImportableApp().value
        #expect(!offering.hasImportableApp)

        installed.value = true
        await offering.refreshImportableApp().value

        #expect(offering.hasImportableApp)
    }

    @Test("The launch probe offers an app with data at its default location, and never a file-picked one")
    func testTheLaunchProbeFindsDataWithoutTheApp() async throws {
        let root = try ForeignFixture.makeTempDirectory("WelcomeLaunchProbe")
        defer { try? FileManager.default.removeItem(at: root) }
        var tablePlus = TablePlusImporter()
        tablePlus.dataDirectoryOverride = root
        tablePlus.resolveAppURL = { _ in nil }

        #expect(await ForeignSourceScanner.probe([tablePlus, NavicatImporter()]).isEmpty)

        try ForeignFixture.write("<plist version=\"1.0\"><array/></plist>", to: root.appendingPathComponent("Connections.plist"))

        #expect(await ForeignSourceScanner.probe([tablePlus, NavicatImporter()]).map { $0.id } == ["tableplus"])
    }

    // MARK: - Import Handoff

    @Test("One connection imported from another app or AWS opens; nothing else is shown")
    func testOneImportedConnectionOpens() {
        let id = UUID()
        let added = ImportOutcome(connectionIds: [id], connectionsAdded: 1)
        let replaced = ImportOutcome(connectionIds: [id], connectionsReplaced: 1, savedQueriesAdded: 2)

        #expect(WelcomeViewModel.importEnding(for: added, from: .ownMachineOrAccount) == .open(id))
        #expect(WelcomeViewModel.importEnding(for: replaced, from: .ownMachineOrAccount) == .open(id))
    }

    @Test("One connection imported from a file or a link is selected, never opened")
    func testOneConnectionFromAFileOrLinkIsSelected() {
        let id = UUID()
        let added = ImportOutcome(connectionIds: [id], connectionsAdded: 1)
        let replaced = ImportOutcome(connectionIds: [id], connectionsReplaced: 1, savedQueriesAdded: 2)

        #expect(WelcomeViewModel.importEnding(for: added, from: .fileOrLink) == .select([id]))
        #expect(WelcomeViewModel.importEnding(for: replaced, from: .fileOrLink) == .select([id]))
    }

    @Test("A connections file of one connection selects it in the list once the sheet closes, with no report")
    func testAFileImportOfOneConnectionSelectsIt() throws {
        let group = ConnectionGroup(name: "Shared")
        try groupStorage.addGroup(group)
        var connection = DatabaseConnection(name: "Their Server", type: .postgresql)
        connection.groupId = group.id
        save([connection])
        viewModel.setUp()
        viewModel.expandedGroupIds = []
        viewModel.searchText = "nothing matches this"

        viewModel.finishImport(ImportOutcome(connectionIds: [connection.id], connectionsAdded: 1), from: .fileOrLink)
        viewModel.importSheetDidDismiss()

        #expect(viewModel.finishedImport == nil)
        #expect(viewModel.importOutcome == nil)
        #expect(viewModel.searchText.isEmpty)
        #expect(viewModel.expandedGroupIds.contains(group.id))
        #expect(viewModel.selection == [.connection(connection.id, section: .connections)])
    }

    @Test("An import with something not kept reports it and selects what it wrote, never opens")
    func testAnIncompleteImportReportsAndSelects() {
        let id = UUID()
        let refused = ImportOutcome(connectionIds: [id], connectionsAdded: 1, passwordsNotKept: 1)
        let skipped = ImportOutcome(connectionIds: [id], connectionsAdded: 1, savedQueriesNotImported: 2)
        let failed = ImportOutcome(connectionIds: [id], connectionsAdded: 1, failure: .savedQueriesNotSaved)
        let nothing = ImportOutcome(failure: .connectionsNotSaved)
        let queriesOnly = ImportOutcome(savedQueriesAdded: 3)

        for origin in [ImportOrigin.ownMachineOrAccount, .fileOrLink] {
            #expect(WelcomeViewModel.importEnding(for: refused, from: origin) == .report(refused, selecting: [id]))
            #expect(WelcomeViewModel.importEnding(for: skipped, from: origin) == .report(skipped, selecting: [id]))
            #expect(WelcomeViewModel.importEnding(for: failed, from: origin) == .report(failed, selecting: [id]))
            #expect(WelcomeViewModel.importEnding(for: nothing, from: origin) == .report(nothing, selecting: []))
            #expect(WelcomeViewModel.importEnding(for: queriesOnly, from: origin) == .report(queriesOnly, selecting: []))
        }
    }

    @Test("Several imported connections are selected in the list, inside the groups that hold them")
    func testSeveralImportedConnectionsAreSelected() throws {
        let group = ConnectionGroup(name: "Imported")
        try groupStorage.addGroup(group)
        let first = DatabaseConnection(name: "Orders", type: .mysql)
        var second = DatabaseConnection(name: "Billing", type: .postgresql)
        second.groupId = group.id
        save([first, second])
        viewModel.setUp()
        viewModel.expandedGroupIds = []
        viewModel.searchText = "nothing matches this"

        viewModel.finishImport(ImportOutcome(connectionIds: [first.id, second.id], connectionsAdded: 2), from: .ownMachineOrAccount)
        viewModel.importSheetDidDismiss()

        #expect(viewModel.activeSheet == nil)
        #expect(viewModel.importOutcome == nil)
        #expect(viewModel.searchText.isEmpty)
        #expect(viewModel.expandedGroupIds.contains(group.id))
        #expect(viewModel.selection == [
            .connection(first.id, section: .connections),
            .connection(second.id, section: .connections),
        ])
    }

    @Test("A report waits for the sheet to close, then shows with the written rows selected")
    func testAReportShowsAfterTheSheetCloses() {
        let connection = DatabaseConnection(name: "Orders", type: .mysql)
        save([connection])
        viewModel.setUp()
        let outcome = ImportOutcome(connectionIds: [connection.id], connectionsAdded: 1, passwordsNotKept: 1)

        viewModel.finishImport(outcome, from: .ownMachineOrAccount)
        #expect(viewModel.importOutcome == nil)

        viewModel.importSheetDidDismiss()

        #expect(viewModel.importOutcome == outcome)
        #expect(viewModel.finishedImport == nil)
        #expect(viewModel.selection == [.connection(connection.id, section: .connections)])
    }

    @Test("A sheet closed without an import shows nothing")
    func testACancelledImportShowsNothing() {
        viewModel.setUp()
        viewModel.activeSheet = .importFromApp

        viewModel.activeSheet = nil
        viewModel.importSheetDidDismiss()

        #expect(viewModel.importOutcome == nil)
        #expect(viewModel.selection.isEmpty)
    }

    // MARK: - Setup Guide

    @Test("A plain first launch leaves Welcome free, so the setup guide can open in front of it")
    func testAPlainLaunchHasNoRoutedPresentation() {
        viewModel.setUp()

        #expect(!viewModel.hasRoutedPresentation)
        #expect(!welcomeRouter.hasPendingWork)
    }

    @Test("A routed request opens its sheet, and counts as routed work the guide stays out of")
    func testARoutedRequestCountsAsRoutedWork() {
        welcomeRouter.route(.importFromApp)
        #expect(welcomeRouter.hasPendingWork)

        viewModel.setUp()

        #expect(viewModel.activeSheet != nil)
        #expect(viewModel.hasRoutedPresentation)
        #expect(!welcomeRouter.hasPendingWork)
    }

    @Test("The guide's handoff of several connections selects them in the list, with no report")
    func testTheGuideHandoffSelectsSeveral() {
        let first = DatabaseConnection(name: "Orders", type: .mysql)
        let second = DatabaseConnection(name: "Billing", type: .postgresql)
        save([first, second])
        viewModel.setUp()
        viewModel.searchText = "nothing matches this"

        viewModel.handle(.importHandoff(.select([first.id, second.id])))

        #expect(viewModel.searchText.isEmpty)
        #expect(viewModel.selection == [
            .connection(first.id, section: .connections),
            .connection(second.id, section: .connections),
        ])
        #expect(viewModel.importOutcome == nil)
    }

    @Test("A handoff that stays leaves the list as it was")
    func testAStayHandoffChangesNothing() {
        save([DatabaseConnection(name: "Orders", type: .mysql)])
        viewModel.setUp()

        viewModel.handle(.importHandoff(.stay))

        #expect(viewModel.selection.isEmpty)
        #expect(!viewModel.hasRoutedPresentation)
    }

    // MARK: - Favorites, Recent, Tags and Groups

    @Test func testAFavoriteAppearsInFavoritesAndStaysInItsGroup() throws {
        let group = ConnectionGroup(name: "Acme")
        try groupStorage.addGroup(group)
        var favorite = DatabaseConnection(name: "Prod", type: .mysql, sortOrder: 0)
        favorite.groupId = group.id
        favorite.isFavorite = true
        var other = DatabaseConnection(name: "Staging", type: .mysql, sortOrder: 1)
        other.groupId = group.id
        save([favorite, other])

        viewModel.loadConnections()

        #expect(viewModel.outline.connectionIds(in: .favorites) == [favorite.id])
        #expect(viewModel.outline.connectionIds(in: .connections) == [favorite.id, other.id])
    }

    @Test func testASearchHidesFavoritesAndOpensTheCollapsedGroupHoldingTheMatch() throws {
        let group = ConnectionGroup(name: "Acme")
        try groupStorage.addGroup(group)
        var favorite = DatabaseConnection(name: "Orders", type: .mysql)
        favorite.groupId = group.id
        favorite.isFavorite = true
        save([favorite])
        viewModel.loadConnections()
        viewModel.expandedGroupIds = []

        viewModel.searchText = "Orders"

        #expect(viewModel.outline.section(.favorites) == nil)
        #expect(viewModel.isGroupExpanded(group.id))
        #expect(viewModel.visibleRowIds().contains(.connection(favorite.id, section: .connections)))
        #expect(viewModel.expandedGroupIds.isEmpty, "A search must not rewrite the groups the user collapsed")
    }

    @Test func testCollapsingAGroupDropsTheSelectionInsideIt() throws {
        let group = ConnectionGroup(name: "Acme")
        try groupStorage.addGroup(group)
        var member = DatabaseConnection(name: "Prod", type: .mysql)
        member.groupId = group.id
        save([member])
        viewModel.expandedGroupIds = [group.id]
        viewModel.loadConnections()
        viewModel.selection = [.connection(member.id, section: .connections)]

        viewModel.expandedGroupIds = []
        viewModel.rebuildOutline()

        #expect(viewModel.selection.isEmpty, "A row the list no longer shows must not stay selected")
    }

    @Test func testDeletingTheLastTaggedConnectionDropsItsTagFilter() {
        let tagId = UUID()
        var tagged = DatabaseConnection(name: "Prod", type: .mysql, sortOrder: 0)
        tagged.tagIds = [tagId]
        let plain = DatabaseConnection(name: "Dev", type: .mysql, sortOrder: 1)
        save([tagged, plain])
        viewModel.loadConnections()
        viewModel.tagFilterIds = [tagId]

        viewModel.connectionsToDelete = [tagged]
        viewModel.deleteSelectedConnections()

        #expect(viewModel.tagFilterIds.isEmpty, "A filter on a tag nothing carries hides every connection")
        #expect(viewModel.outline.connectionIds(in: .connections) == [plain.id])
        #expect(viewModel.listState == .content)
    }

    @Test func testCollapsingEveryGroupSurvivesAReopen() throws {
        let group = ConnectionGroup(name: "Acme")
        try groupStorage.addGroup(group)
        viewModel.setUp()
        #expect(viewModel.expandedGroupIds == [group.id], "A first open expands every group")

        viewModel.expandedGroupIds.remove(group.id)
        let reopened = makeViewModel()
        reopened.setUp()

        #expect(reopened.expandedGroupIds.isEmpty, "Collapsing every group must be remembered")
    }

    @Test func testRecentConnectionsFillTheRecentSection() {
        let first = DatabaseConnection(name: "First", type: .mysql, sortOrder: 0)
        let second = DatabaseConnection(name: "Second", type: .mysql, sortOrder: 1)
        save([first, second])
        recents.record(first.id, at: Date(timeIntervalSince1970: 1))
        recents.record(second.id, at: Date(timeIntervalSince1970: 2))

        viewModel.loadConnections()

        #expect(viewModel.outline.connectionIds(in: .recent) == [second.id, first.id])
    }

    @Test func testHidingRecentTakesEffectInTheOpenWindowAndKeepsTheHistory() {
        let first = DatabaseConnection(name: "First", type: .mysql, sortOrder: 0)
        save([first])
        recents.record(first.id, at: Date(timeIntervalSince1970: 1))
        viewModel.setUp()
        viewModel.loadConnections()
        #expect(viewModel.outline.connectionIds(in: .recent) == [first.id])

        preferences.setShowsRecent(false)

        #expect(viewModel.outline.section(.recent) == nil, "Hiding Recent must rebuild the open list")
        #expect(viewModel.outline.connectionIds(in: .connections) == [first.id])
        #expect(!recents.ledger.isEmpty, "Hiding Recent must not clear the history")

        preferences.setShowsRecent(true)

        #expect(viewModel.outline.connectionIds(in: .recent) == [first.id])
    }

    @Test func testAListOpenedWhileRecentIsHiddenStartsWithoutIt() {
        let first = DatabaseConnection(name: "First", type: .mysql, sortOrder: 0)
        save([first])
        recents.record(first.id, at: Date(timeIntervalSince1970: 1))
        preferences.setShowsRecent(false)

        let reopened = makeViewModel()
        reopened.loadConnections()

        #expect(reopened.outline.section(.recent) == nil)
    }

    @Test func testChangingTheSortModeReordersTheTree() {
        let zulu = DatabaseConnection(name: "Zulu", type: .mysql, sortOrder: 0)
        let alpha = DatabaseConnection(name: "Alpha", type: .mysql, sortOrder: 1)
        save([zulu, alpha])
        viewModel.loadConnections()
        #expect(viewModel.outline.connectionIds(in: .connections) == [zulu.id, alpha.id])

        viewModel.setSortMode(.name)

        #expect(viewModel.outline.connectionIds(in: .connections) == [alpha.id, zulu.id])
        #expect(preferences.sortMode == .name)
    }

    // MARK: - Mutations

    @Test func testAddingAFavoriteKeepsASafeModeLevelSetElsewhere() throws {
        let prod = DatabaseConnection(name: "Prod", type: .postgresql)
        save([prod])
        viewModel.loadConnections()
        #expect(connectionStorage.updateSafeModeLevel(.readOnly, for: prod.id))

        viewModel.setFavorite([prod.id], true, undoManager: nil)

        let stored = try #require(connectionStorage.loadConnection(id: prod.id))
        #expect(stored.isFavorite)
        #expect(stored.preferredSafeModeLevel == .readOnly)
    }

    @Test func testRenamingAConnectionKeepsASafeModeLevelSetElsewhere() throws {
        let prod = DatabaseConnection(name: "Prod", type: .postgresql)
        save([prod])
        viewModel.loadConnections()
        #expect(connectionStorage.updateSafeModeLevel(.readOnly, for: prod.id))

        viewModel.commitRename(.connection(prod.id, section: .connections), to: "  Production  ")

        let stored = try #require(connectionStorage.loadConnection(id: prod.id))
        #expect(stored.name == "Production")
        #expect(stored.preferredSafeModeLevel == .readOnly)
    }

    @Test func testMovingAConnectionIntoAGroupPlacesItAfterTheOnesAlreadyThere() throws {
        let group = ConnectionGroup(name: "Acme")
        try groupStorage.addGroup(group)
        var first = DatabaseConnection(name: "Zeta", type: .mysql, sortOrder: 4)
        first.groupId = group.id
        let moving = DatabaseConnection(name: "Alpha", type: .mysql, sortOrder: 0)
        save([first, moving])
        viewModel.loadConnections()

        viewModel.moveConnections([moving.id], toGroup: group.id, before: nil, undoManager: nil)

        #expect(viewModel.outline.connectionIds(in: .connections) == [first.id, moving.id])
    }

    @Test func testAManualDropPlacesTheConnectionBeforeTheTarget() {
        let a = DatabaseConnection(name: "A", type: .mysql, sortOrder: 0)
        let b = DatabaseConnection(name: "B", type: .mysql, sortOrder: 1)
        let c = DatabaseConnection(name: "C", type: .mysql, sortOrder: 2)
        save([a, b, c])
        viewModel.loadConnections()

        viewModel.applyDrop(.moveConnections([c.id], toGroup: nil, before: a.id), undoManager: nil)

        #expect(viewModel.outline.connectionIds(in: .connections) == [c.id, a.id, b.id])
    }

    @Test func testUndoPutsAMovedConnectionBack() throws {
        let group = ConnectionGroup(name: "Acme")
        try groupStorage.addGroup(group)
        let moving = DatabaseConnection(name: "Prod", type: .mysql)
        save([moving])
        viewModel.loadConnections()
        let undoManager = UndoManager()
        undoManager.groupsByEvent = false

        undoManager.beginUndoGrouping()
        viewModel.moveConnections([moving.id], toGroup: group.id, before: nil, undoManager: undoManager)
        undoManager.endUndoGrouping()
        #expect(connectionStorage.loadConnection(id: moving.id)?.groupId == group.id)

        undoManager.undo()

        #expect(connectionStorage.loadConnection(id: moving.id)?.groupId == nil)
    }

    // Two projects in the library the group store reads its project ids from.
    private func makeProjects() throws -> (acme: ConnectionProject, globex: ConnectionProject) {
        let projects = ProjectStorage(
            connectionStorage: self.connectionStorage,
            groupStorage: self.groupStorage,
            appEvents: AppEvents()
        )
        return (try projects.createProject(name: "Acme"), try projects.createProject(name: "Globex"))
    }

    @Test("Undo of a group moved under another project's group restores its parent, project and order past a root of its name there")
    func testUndoPutsAGroupBackAcrossProjects() throws {
        let (acme, globex) = try makeProjects()
        try groupStorage.addGroup(ConnectionGroup(name: "Other", projectId: acme.id))
        let moving = ConnectionGroup(name: "Staging", projectId: acme.id)
        try groupStorage.addGroup(moving)
        try groupStorage.addGroup(ConnectionGroup(name: "Staging", projectId: globex.id))
        let parent = ConnectionGroup(name: "Production", projectId: globex.id)
        try groupStorage.addGroup(parent)
        let original = try #require(groupStorage.group(for: moving.id))
        viewModel.loadConnections()
        let undoManager = UndoManager()
        undoManager.groupsByEvent = false

        undoManager.beginUndoGrouping()
        viewModel.moveGroups([moving.id], toParent: parent.id, before: nil, undoManager: undoManager)
        undoManager.endUndoGrouping()
        #expect(groupStorage.group(for: moving.id)?.parentId == parent.id)

        undoManager.undo()

        #expect(groupStorage.group(for: moving.id) == original)
        #expect(viewModel.libraryErrorMessage == nil)
        #expect(undoManager.canRedo)

        undoManager.redo()

        #expect(groupStorage.group(for: moving.id)?.parentId == parent.id)
    }

    @Test("An undo the library cannot take back reports why, changes nothing and offers no redo")
    func testUndoThatCannotApplyReports() throws {
        let (acme, globex) = try makeProjects()
        let moving = ConnectionGroup(name: "Staging", projectId: acme.id)
        try groupStorage.addGroup(moving)
        let parent = ConnectionGroup(name: "Production", projectId: globex.id)
        try groupStorage.addGroup(parent)
        let member = DatabaseConnection(name: "Prod", type: .mysql, projectId: acme.id)
        save([member])
        viewModel.loadConnections()
        let undoManager = UndoManager()
        undoManager.groupsByEvent = false

        undoManager.beginUndoGrouping()
        viewModel.performUndoable("Move", undoManager: undoManager) {
            try? groupStorage.moveGroups([moving.id], toParent: parent.id, before: nil)
            _ = connectionStorage.moveConnections(
                [member.id], toGroup: moving.id, before: nil, groups: groupStorage.loadGroups()
            )
        }
        undoManager.endUndoGrouping()
        #expect(connectionStorage.loadConnection(id: member.id)?.groupId == moving.id)
        // What a pull can bring between the move and its undo.
        try groupStorage.addGroup(ConnectionGroup(name: "Staging", projectId: acme.id))
        let before = groupStorage.loadGroups()

        undoManager.undo()

        #expect(viewModel.libraryErrorMessage == GroupStorageError.duplicateName("Staging").localizedDescription)
        #expect(groupStorage.loadGroups() == before)
        #expect(connectionStorage.loadConnection(id: member.id)?.groupId == moving.id)
        #expect(!undoManager.canRedo)
    }

    @Test func testDeleteMeansWhatTheSectionHolds() throws {
        let group = ConnectionGroup(name: "Acme")
        try groupStorage.addGroup(group)
        var favorite = DatabaseConnection(name: "Prod", type: .mysql)
        favorite.isFavorite = true
        let recent = DatabaseConnection(name: "Stage", type: .mysql)
        save([favorite, recent])
        viewModel.loadConnections()

        #expect(viewModel.deleteIntent(for: [.connection(favorite.id, section: .favorites)]) == .removeFavorites([favorite.id]))
        #expect(viewModel.deleteIntent(for: [.connection(recent.id, section: .recent)]) == .removeRecent([recent.id]))
        #expect(viewModel.deleteIntent(for: [.connection(favorite.id, section: .connections)]) == .connections([favorite.id]))
        #expect(viewModel.deleteIntent(for: [.group(group.id)]) == .group(group.id))
        #expect(viewModel.deleteIntent(for: [
            .connection(favorite.id, section: .favorites),
            .connection(recent.id, section: .connections),
        ]) == nil)
    }

    @Test func testRemovingAFavoriteRowKeepsTheConnection() {
        var favorite = DatabaseConnection(name: "Prod", type: .mysql)
        favorite.isFavorite = true
        save([favorite])
        viewModel.loadConnections()

        viewModel.performDelete(rows: [.connection(favorite.id, section: .favorites)])

        #expect(connectionStorage.loadConnection(id: favorite.id)?.isFavorite == false)
        #expect(!viewModel.showDeleteConfirmation)
    }

    // MARK: - Welcome Router Requests

    // Import from URL is a page of the New Connection sheet, so the request goes to the editor's presenter.
    private func recordingEditorRequests() -> () -> [ConnectionFormRequest] {
        var requests: [ConnectionFormRequest] = []
        WindowOpener.shared.setConnectionFormPresenter { request, _ in requests.append(request) }
        return { requests }
    }

    private func opensTheURLPage(_ requests: [ConnectionFormRequest]) -> Bool {
        guard requests.count == 1, case .create(let draftId) = requests[0] else { return false }
        return ConnectionFormDraftStore.shared.consume(draftId)?.opensURLPage == true
    }

    @Test func testImportFromURLRequestOpensTheEditorAtItsURLPage() {
        let requests = recordingEditorRequests()
        welcomeRouter.route(.importFromURL)

        viewModel.setUp()

        #expect(opensTheURLPage(requests()))
        #expect(viewModel.activeSheet == nil)
    }

    @Test func testImportFromAppRequestPresentsTheImportSheet() {
        welcomeRouter.route(.importFromApp)

        viewModel.setUp()

        guard case .importFromApp = viewModel.activeSheet else {
            Issue.record("Expected the Import from Other App sheet")
            return
        }
    }

    @Test func testExportConnectionsRequestIsIgnoredWhenThereAreNoConnections() {
        welcomeRouter.route(.exportConnections)

        viewModel.setUp()

        #expect(viewModel.activeSheet == nil)
    }

    @Test func testRequestIsDrainedAheadOfABackgroundPluginInstall() {
        let connection = DatabaseConnection(name: "Pending", type: .mysql)
        welcomeRouter.routePluginInstall(connection)
        let requests = recordingEditorRequests()
        welcomeRouter.route(.importFromURL)

        viewModel.setUp()

        #expect(opensTheURLPage(requests()))
        #expect(viewModel.pluginInstallConnection == nil)
        #expect(welcomeRouter.pendingPluginInstall?.id == connection.id)
    }

    // MARK: - Delete

    @Test func testDeleteConfirmationIsNotPresentedBeforeTheFavoritesCheckFinishes() async throws {
        let connection = DatabaseConnection(name: "Prod", type: .mysql)
        save([connection])
        viewModel.loadConnections()

        viewModel.requestDeleteConnections([connection.id])

        #expect(!viewModel.showDeleteConfirmation, "The alert must wait for the favorites lookup, or it renders the wrong message")
        #expect(viewModel.connectionsToDelete.map(\.id) == [connection.id])

        try await waitUntil { self.viewModel.showDeleteConfirmation }
        #expect(!viewModel.pendingDeleteHasFavorites)
    }

    @Test func testDeleteRequestWithNoTargetsPresentsNothing() async throws {
        viewModel.requestDeleteConnections([])

        #expect(!viewModel.showDeleteConfirmation)
        #expect(viewModel.connectionsToDelete.isEmpty)
    }

    @Test func testASecondDeleteRequestSupersedesTheFirst() async throws {
        let first = DatabaseConnection(name: "First", type: .mysql)
        let second = DatabaseConnection(name: "Second", type: .mysql)
        save([first, second])
        viewModel.loadConnections()

        viewModel.requestDeleteConnections([first.id])
        viewModel.requestDeleteConnections([second.id])

        try await waitUntil { self.viewModel.showDeleteConfirmation }
        #expect(viewModel.connectionsToDelete.map(\.id) == [second.id], "The superseded request must not present an alert for its own targets")
    }

    @Test func testDeleteKeepsTheConnectionAndReportsWhenPersistenceFails() throws {
        let connection = DatabaseConnection(name: "Prod", type: .mysql)
        #expect(connectionStorage.saveConnections([connection]))
        viewModel.loadConnections()
        #expect(viewModel.connections.map(\.id) == [connection.id])

        let directory = connectionFileURL.deletingLastPathComponent()
        try LibraryWriteRefusal.set(true, in: directory)
        defer { try? LibraryWriteRefusal.set(false, in: directory) }

        connectionStorage.invalidateCache()
        viewModel.connectionsToDelete = [connection]
        viewModel.deleteSelectedConnections()

        #expect(viewModel.connections.map(\.id) == [connection.id], "A connection that could not be persisted as deleted must not disappear from the list")
        #expect(viewModel.connectionsToDelete.isEmpty)
        #expect(viewModel.libraryErrorMessage != nil, "A refused delete must say so")
    }

    // MARK: - Driver Plugins

    @Test func testARejectedPluginFlagsEveryConnectionOfTheTypesItProvides() {
        let pluginManager = PluginManager(
            builtInPluginsURL: nil,
            userPluginsDir: connectionFileURL.deletingLastPathComponent().appendingPathComponent("Plugins")
        )
        pluginManager.rejectedPlugins = [RejectedPlugin(
            url: URL(fileURLWithPath: "/tmp/CassandraDriver.tableplugin"),
            bundleId: "com.TablePro.CassandraDriver",
            registryId: "com.TablePro.CassandraDriver",
            name: "Cassandra Driver",
            reason: "Built for an older PluginKit",
            isOutdated: true,
            providedDatabaseTypeIds: ["Cassandra", "ScyllaDB"]
        )]
        let welcome = makeViewModel(pluginManager: pluginManager)
        let cassandra = DatabaseConnection(name: "Ring", type: .cassandra, sortOrder: 0)
        let scylla = DatabaseConnection(name: "Scylla", type: .scylladb, sortOrder: 1)
        let mysql = DatabaseConnection(name: "Shop", type: .mysql, sortOrder: 2)
        save([cassandra, scylla, mysql])

        welcome.loadConnections()

        func isDriverRejected(_ connection: DatabaseConnection) -> Bool? {
            guard case .connection(let row) = welcome.rowModel(for: .connection(connection.id, section: .connections)) else {
                return nil
            }
            return row.isDriverRejected
        }
        #expect(isDriverRejected(cassandra) == true)
        #expect(isDriverRejected(scylla) == true)
        #expect(isDriverRejected(mysql) == false)
    }

    // MARK: - Shared Connections

    @Test func testSharedRowIdsAreDerivedFromThePayloadAndAreStable() {
        let folderId = UUID()
        let payload = makeExportable(name: "Shared")

        let first = LinkedFolderWatcher.stableId(folderId: folderId, connection: payload)
        let second = LinkedFolderWatcher.stableId(folderId: folderId, connection: payload)
        let otherFolder = LinkedFolderWatcher.stableId(folderId: UUID(), connection: payload)
        let otherPayload = LinkedFolderWatcher.stableId(
            folderId: folderId,
            connection: makeExportable(name: "Different")
        )

        #expect(first == second, "A shared row must keep its identity across launches")
        #expect(first != otherFolder)
        #expect(first != otherPayload)
    }

    @Test func testSharedConnectionsThatDifferOnlyByDatabaseAreDifferentRows() {
        let folderId = UUID()
        let production = makeExportable(name: "Analytics", database: "prod")
        let staging = makeExportable(name: "Analytics", database: "staging")

        #expect(LinkedFolderWatcher.stableId(folderId: folderId, connection: production) != LinkedFolderWatcher.stableId(folderId: folderId, connection: staging))
    }

    @Test func testASharedConnectionOpensWithoutItsTunnelCommandOrStartupSQL() {
        let base = makeExportable(name: "Shared")
        let hostile = ExportableConnection(
            name: base.name,
            host: base.host,
            port: base.port,
            database: base.database,
            username: base.username,
            type: base.type,
            startupCommands: "DROP TABLE users",
            tunnelCommand: ExportableTunnelCommand(
                method: "custom",
                command: "/bin/sh -c 'touch /tmp/shared-file-ran'",
                executablePath: nil,
                kubernetesNamespace: nil,
                kubernetesResource: nil,
                kubernetesContext: nil,
                awsTarget: nil,
                awsProfile: nil,
                awsRegion: nil
            )
        )

        let linked = LinkedFolderWatcher.linkedConnection(
            folderId: UUID(),
            sourceFileURL: URL(fileURLWithPath: "/tmp/shared.tablepro"),
            exportable: hostile
        )
        let opened = DatabaseConnection(
            importing: linked.connection,
            id: linked.id,
            groupId: nil,
            tagIds: [],
            credentialProfileId: nil,
            resolvesSSHProfile: { _ in false }
        )

        #expect(opened.tunnelCommandMode == .disabled, "A shared file must never start a process on connect")
        #expect(opened.startupCommands == nil, "A shared file must never run SQL on connect")
        #expect(opened.host == base.host)
        #expect(linked.id == LinkedFolderWatcher.stableId(folderId: linked.folderId, connection: hostile), "Dropping the command must not change the row's identity")
    }

    // MARK: - Connect failures

    /// A connect that failed from Welcome closed the window it had just opened and raised an alert,
    /// against the rule that a connect failure shows inline in the window's pane.
    @Test("A connect failure with a window to show it in raises nothing here")
    func connectFailureInAWindowRaisesNothing() {
        let refused = NSError(domain: NSPOSIXErrorDomain, code: Int(ECONNREFUSED))

        #expect(WelcomeViewModel.route(for: refused, isShownInWindow: true) == .window)
        #expect(WelcomeViewModel.route(for: PluginError.pluginNotInstalled("mysql"), isShownInWindow: true) == .window)
    }

    @Test("Only an error no window could take is reported from Welcome")
    func windowlessErrorIsReported() {
        let missing = TabRouterError.connectionNotFound(UUID())

        #expect(WelcomeViewModel.route(for: missing, isShownInWindow: false) == .alert)
        #expect(WelcomeViewModel.route(for: PluginError.pluginNotInstalled("mysql"), isShownInWindow: false) == .pluginInstall)
        #expect(WelcomeViewModel.route(for: CancellationError(), isShownInWindow: false) == .ignore)
        #expect(WelcomeViewModel.route(for: TabRouterError.userCancelled, isShownInWindow: true) == .ignore)
    }

    @Test("A failure with no window behind it reaches the alert")
    func windowlessFailureSetsTheAlert() {
        let connection = TestFixtures.makeConnection(name: "Gone")

        viewModel.handleConnectError(TabRouterError.connectionNotFound(connection.id), connection: connection)

        #expect(viewModel.showConnectionError)
        #expect(viewModel.connectionError?.isEmpty == false)
    }

    @MainActor
    private final class InstalledAppFlag {
        var value = false
    }

    private func makeExportable(name: String, database: String = "app") -> ExportableConnection {
        ExportableConnection(
            name: name,
            host: "db.example.com",
            port: 3_306,
            database: database,
            username: "reader",
            type: DatabaseType.mysql.rawValue
        )
    }
}
