import Foundation
import TableProDatabase
@testable import TableProMobile
import TableProModels
import TableProSync
import TableProSyncTransport
import Testing

@MainActor
@Suite("App state library writes")
struct AppStateLibraryTests {
    private let fixture: AppStateFixture
    private let searchIndex = RecordingSearchIndex()
    private let widgetWrites = WidgetWriteCounter()

    private var metadata: SyncMetadataStorage { fixture.metadata }

    init() throws {
        fixture = try AppStateFixture()
    }

    private func makePublisher() -> ConnectionLibraryPublisher {
        let widgetWrites = widgetWrites
        return ConnectionLibraryPublisher(
            searchIndex: searchIndex,
            readWidgetItems: { [] },
            writeWidgetItems: { _ in widgetWrites.total += 1 },
            refreshShortcutParameters: {},
            defaults: fixture.defaults
        )
    }

    private func makeState(
        syncEnabled: Bool,
        secureStore: any SecureStore = MockSecureStore(),
        publisher: ConnectionLibraryPublisher? = nil
    ) -> AppState {
        fixture.makeState(
            syncEnabled: syncEnabled,
            secureStore: secureStore,
            libraryPublisher: publisher ?? makePublisher()
        )
    }

    // A read-only mode does not hold, since the core sets its folder back to 0700 before each write; a locked folder
    // refuses that too. The lock comes off on every way out, or the fixture's folder could never be deleted.
    private func whileLocked(_ folder: URL, _ body: () throws -> Void) throws {
        try FileManager.default.setAttributes([.immutable: true], ofItemAtPath: folder.path)
        defer {
            do {
                try FileManager.default.setAttributes([.immutable: false], ofItemAtPath: folder.path)
            } catch {
                Issue.record("The lock on \(folder.path) stayed: \(error)")
            }
        }
        try body()
    }

    @Test("A library that failed to load refuses every write and leaves the file alone")
    func failedLoadRefusesWrites() throws {
        let unreadable = Data("{ not json".utf8)
        try unreadable.write(to: fixture.connectionsFile)
        let state = makeState(syncEnabled: false)

        #expect(state.loadStatus == .failed)
        #expect(state.isLibraryWritable == false)
        #expect(state.addConnection(DatabaseConnection(name: "New", type: .mysql)) == false)
        #expect(state.addGroup(ConnectionGroup(name: "Team")) == .refused)
        #expect(state.addTag(ConnectionTag(name: "prod")) == .refused)
        #expect(state.mutateConnection(UUID()) { $0.name = "Edited" } == .refused)
        #expect(state.mutateGroup(UUID()) { $0.name = "Edited" } == .refused)
        #expect(state.mutateTag(UUID()) { $0.name = "Edited" } == .refused)
        #expect(throws: SampleDatabaseError.libraryUnavailable) {
            try state.openSampleDatabase()
        }
        #expect(try Data(contentsOf: fixture.connectionsFile) == unreadable)
    }

    @Test("One connection that does not decode leaves the rest usable, and a save writes it back as it was")
    func unreadableConnectionKeepsTheLibrary() throws {
        let kept = DatabaseConnection(name: "Kept", type: .postgresql)
        let keptJSON = try String(decoding: JSONEncoder().encode(kept), as: UTF8.self)
        try Data(#"[\#(keptJSON),{"id":"not-a-uuid","name":"Unreadable"}]"#.utf8).write(to: fixture.connectionsFile)
        let state = makeState(syncEnabled: false)

        #expect(state.loadStatus == .ready)
        #expect(state.connections.map { $0.id } == [kept.id])
        #expect(state.addConnection(DatabaseConnection(name: "New", type: .mysql)))

        let rows = try #require(
            try JSONSerialization.jsonObject(with: Data(contentsOf: fixture.connectionsFile)) as? [NSDictionary]
        )
        #expect(rows.compactMap { $0["name"] as? String } == ["Kept", "New", "Unreadable"])
        #expect(rows.last?["id"] as? String == "not-a-uuid")
    }

    @Test("A DuckDB connection saved without file access bound to its file loads with it off")
    func savedDuckDBConnectionLoadsWithoutFileAccess() throws {
        let saved = DatabaseConnection(name: "Cube", type: .duckdb, database: "/data/cube.duckdb")
        try JSONEncoder().encode([saved]).write(to: fixture.connectionsFile)

        let loaded = try #require(makeState(syncEnabled: false).connections.first { $0.id == saved.id })

        #expect(!loaded.allowsDuckDBFileAccess)
    }

    @Test("A pulled record that names its file in the other spelling of é is applied")
    func pulledRespellingIsApplied() throws {
        let state = makeState(syncEnabled: false)
        let stored = DatabaseConnection(name: "Cube", type: .duckdb, database: "/data/caf\u{E9}.duckdb")
        #expect(state.addConnection(stored))
        var pulled = try #require(state.connections.first { $0.id == stored.id })
        pulled.database = "/data/cafe\u{301}.duckdb"

        #expect(state.applySyncedConnections([pulled]))

        let applied = try #require(state.connections.first { $0.id == stored.id })
        #expect(Array(applied.database.utf8) == Array("/data/cafe\u{301}.duckdb".utf8))
    }

    @Test("A connections file that no longer parses comes back as last saved")
    func damagedConnectionsFileIsRestored() throws {
        let first = DatabaseConnection(name: "First", type: .postgresql)
        let second = DatabaseConnection(name: "Second", type: .mysql)
        let writer = makeState(syncEnabled: false)
        #expect(writer.addConnection(first))
        #expect(writer.addConnection(second))
        let backupURL = fixture.connectionsFile.appendingPathExtension("backup")
        #expect(try Data(contentsOf: backupURL) == Data(contentsOf: fixture.connectionsFile))

        let damaged = Data(#"[{"id":"#.utf8)
        try damaged.write(to: fixture.connectionsFile)
        let state = makeState(syncEnabled: false)

        #expect(state.loadStatus == .ready)
        #expect(state.connections.map { $0.id } == [first.id, second.id])
        #expect(try Data(contentsOf: fixture.connectionsFile.appendingPathExtension("unreadable")) == damaged)
        #expect(try Data(contentsOf: fixture.connectionsFile) == Data(contentsOf: backupURL))
    }

    @Test("A group or tag that does not decode leaves the library usable and stays in its file")
    func unreadableGroupAndTagKeepTheLibrary() throws {
        let group = ConnectionGroup(name: "Team")
        let tag = ConnectionTag(name: "prod")
        let groupJSON = try String(decoding: JSONEncoder().encode(group), as: UTF8.self)
        let tagJSON = try String(decoding: JSONEncoder().encode(tag), as: UTF8.self)
        let groupsFile = fixture.libraryDirectory.appendingPathComponent("groups.json")
        let tagsFile = fixture.libraryDirectory.appendingPathComponent("tags.json")
        try Data(#"[\#(groupJSON),{"id":"bad-group"}]"#.utf8).write(to: groupsFile)
        try Data(#"[\#(tagJSON),{"id":"bad-tag"}]"#.utf8).write(to: tagsFile)
        let state = makeState(syncEnabled: false)

        #expect(state.loadStatus == .ready)
        #expect(state.groups.map { $0.id } == [group.id])
        #expect(state.tags.map { $0.id } == [tag.id])
        #expect(state.addGroup(ConnectionGroup(name: "Ops")).isSaved)
        #expect(state.addTag(ConnectionTag(name: "staging")).isSaved)

        for (file, unreadableId) in [(groupsFile, "bad-group"), (tagsFile, "bad-tag")] {
            let rows = try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [NSDictionary])
            #expect(rows.count == 3)
            #expect(rows.last?["id"] as? String == unreadableId)
        }
    }

    @Test("A tag file whose only record cannot be read keeps it instead of taking the presets")
    func unreadablePresetTagIsKept() throws {
        let preset = try #require(ConnectionTag.presets.first)
        let tagsFile = fixture.libraryDirectory.appendingPathComponent("tags.json")
        try Data(#"[{"id":"\#(preset.id.uuidString)","name":5}]"#.utf8).write(to: tagsFile)
        let state = makeState(syncEnabled: false)

        #expect(state.loadStatus == .ready)
        #expect(state.tags.isEmpty)
        #expect(state.addTag(ConnectionTag(name: "qa-west")).isSaved)

        let rows = try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: tagsFile)) as? [NSDictionary])
        #expect(rows.count == 2)
        #expect(rows.last?["id"] as? String == preset.id.uuidString)
        #expect(rows.last?["name"] as? Int == 5)
    }

    @Test("Opening the sample twice keeps one sample connection, and it is never marked for sync")
    func sampleIsLocal() throws {
        let state = makeState(syncEnabled: true)

        let first = try state.openSampleDatabase()
        let second = try state.openSampleDatabase()

        #expect(first == second)
        #expect(state.connections.filter(\.isSample).count == 1)
        #expect(state.connections.first?.database == SampleDatabaseInstaller.fileName)
        #expect(!metadata.dirtyIds(for: .connection).contains(first.uuidString))

        state.removeConnections([first])
        #expect(metadata.tombstones(for: .connection).isEmpty)
    }

    @Test("An ordinary connection is marked for sync while sync is on")
    func ordinaryConnectionIsMarked() {
        let state = makeState(syncEnabled: true)
        let connection = DatabaseConnection(name: "Prod", type: .postgresql)

        #expect(state.addConnection(connection))
        #expect(metadata.dirtyIds(for: .connection).contains(connection.id.uuidString))
    }

    @Test("A change made while sync is off waits for sync instead of being dropped")
    func changeWaitsWhileOff() {
        let state = makeState(syncEnabled: false)
        let connection = DatabaseConnection(name: "Prod", type: .postgresql)

        #expect(state.addConnection(connection))
        #expect(metadata.dirtyIds(for: .connection).contains(connection.id.uuidString))
    }

    // Changed on purpose: the origin page replaces the welcome page and has its own seen key.
    @Test("Closing the first run without answering records every question as declined")
    func dismissedFirstRunDeclines() {
        let state = makeState(syncEnabled: false)

        state.finishFirstRun(pages: [.origin, .iCloud, .usageData])

        #expect(state.onboarding.hasSeenOrigin)
        #expect(state.onboarding.syncChoice == false)
        #expect(state.onboarding.usageDataChoice == false)
    }

    @Test("An answer given during the first run is kept when the sheet closes")
    func answeredChoiceKept() {
        let state = makeState(syncEnabled: false)
        state.setUsageDataEnabled(true)

        state.finishFirstRun(pages: [.origin, .usageData])

        #expect(state.onboarding.usageDataChoice == true)
    }

    @Test("A first run without the origin page leaves it unseen")
    func firstRunWithoutOriginLeavesItUnseen() {
        let state = makeState(syncEnabled: false)

        state.finishFirstRun(pages: [.iCloud, .usageData])

        #expect(state.onboarding.hasSeenOrigin == false)
    }

    @Test("A library with connections leaves the origin out and marks it seen at once")
    func connectionsGateOutOrigin() {
        let state = makeState(syncEnabled: false)
        #expect(state.addConnection(DatabaseConnection(name: "Prod", type: .postgresql)))

        let presentation = state.planLaunch(version: "1.0")

        #expect(presentation == .firstRun([.iCloud, .usageData]))
        #expect(state.onboarding.hasSeenOrigin)
    }

    @Test("The sample database counts as a connection")
    func sampleGatesOutOrigin() throws {
        let state = makeState(syncEnabled: false)
        _ = try state.openSampleDatabase()

        let presentation = state.planLaunch(version: "1.0")

        #expect(presentation == .firstRun([.iCloud, .usageData]))
        #expect(state.onboarding.hasSeenOrigin)
    }

    @Test("An empty library shows the origin, and only closing the sheet marks it seen")
    func emptyLibraryShowsOrigin() {
        let state = makeState(syncEnabled: false)

        let presentation = state.planLaunch(version: "1.0")

        #expect(presentation == .firstRun([.origin, .iCloud, .usageData]))
        #expect(state.onboarding.hasSeenOrigin == false)
    }

    @Test("A library that failed to load shows no origin and leaves it unseen")
    func failedLibraryLeavesOriginUnseen() throws {
        try Data("{ not json".utf8).write(to: fixture.connectionsFile)
        let state = makeState(syncEnabled: false)

        let presentation = state.planLaunch(version: "1.0")

        #expect(presentation == .firstRun([.iCloud, .usageData]))
        #expect(state.onboarding.hasSeenOrigin == false)
    }

    // MARK: - Spotlight, tags and Handoff

    @Test("Deleting a connection takes it out of Spotlight and leaves the rest")
    func deletionLeavesTheIndex() async {
        let publisher = makePublisher()
        let state = makeState(syncEnabled: false, publisher: publisher)
        let kept = DatabaseConnection(name: "Kept", type: .postgresql)
        let deleted = DatabaseConnection(name: "Deleted", type: .postgresql)
        #expect(state.addConnection(kept))
        #expect(state.addConnection(deleted))

        state.removeConnections([deleted.id])
        await publisher.settle()

        #expect(searchIndex.indexedIds == [kept.id])
    }

    @Test("A connection deleted on another device leaves Spotlight when sync merges")
    func syncedDeletionLeavesTheIndex() async throws {
        let publisher = makePublisher()
        let state = makeState(syncEnabled: false, publisher: publisher)
        let kept = DatabaseConnection(name: "Kept", type: .postgresql)
        let deleted = DatabaseConnection(name: "Deleted", type: .postgresql)
        #expect(state.addConnection(kept))
        #expect(state.addConnection(deleted))

        let merged = state.connections.filter { $0.id != deleted.id }
        state.applySyncedConnections(merged)
        await publisher.settle()

        #expect(state.connections.map(\.id) == [kept.id])
        #expect(searchIndex.indexedIds == [kept.id])
    }

    @Test("Deleting a group keeps its connections searchable at the top level")
    func groupDeletionKeepsConnectionsIndexed() async {
        let publisher = makePublisher()
        let state = makeState(syncEnabled: false, publisher: publisher)
        let group = ConnectionGroup(name: "Team")
        #expect(state.addGroup(group) == .applied)
        let member = DatabaseConnection(name: "Member", type: .postgresql, groupId: group.id)
        #expect(state.addConnection(member))

        state.deleteGroup(group.id)
        await publisher.settle()

        #expect(state.connections.first?.groupId == nil)
        #expect(searchIndex.indexedIds == [member.id])
    }

    @Test("A library that failed to load refuses a sync merge and publishes nothing until it loads")
    func failedLoadPublishesNothing() async throws {
        let file = fixture.connectionsFile
        let unreadable = Data("{ not json".utf8)
        try unreadable.write(to: file)
        let publisher = makePublisher()
        let state = makeState(syncEnabled: false, publisher: publisher)

        state.applySyncedConnections([DatabaseConnection(name: "Merged", type: .postgresql)])
        await publisher.settle()

        #expect(try Data(contentsOf: file) == unreadable)
        #expect(searchIndex.replacements.isEmpty)
        #expect(widgetWrites.total == 0)

        let repaired = DatabaseConnection(name: "Repaired", type: .postgresql)
        try JSONEncoder().encode([repaired]).write(to: file)
        state.retryLoadIfFailed()
        await publisher.settle()

        #expect(searchIndex.indexedIds == [repaired.id])
    }

    @Test("Deleting the sample and opening it again leaves only the new sample in Spotlight")
    func reopenedSampleReplacesTheOld() async throws {
        let publisher = makePublisher()
        let state = makeState(syncEnabled: false, publisher: publisher)

        let first = try state.openSampleDatabase()
        state.removeConnections([first])
        let second = try state.openSampleDatabase()
        await publisher.settle()

        #expect(first != second)
        #expect(searchIndex.indexedIds == [second])
    }

    @Test("Deleting a tag strips it from the connections that carry it and syncs only those")
    func tagDeletionStripsCarriers() throws {
        let state = makeState(syncEnabled: true)
        let tag = ConnectionTag(name: "Staging", color: .orange)
        state.addTag(tag)
        let carrier = DatabaseConnection(name: "Carrier", type: .postgresql, tagIds: [tag.id])
        let bystander = DatabaseConnection(name: "Bystander", type: .postgresql)
        #expect(state.addConnection(carrier))
        #expect(state.addConnection(bystander))
        let sample = try state.openSampleDatabase()
        #expect(state.mutateConnection(sample) { $0.tagIds = [tag.id] } == .applied)
        metadata.clearDirty(type: .connection)

        #expect(state.deleteTag(tag.id))

        #expect(!state.tags.contains { $0.id == tag.id })
        #expect(state.connections.allSatisfy { !$0.tagIds.contains(tag.id) })
        #expect(metadata.dirtyIds(for: .connection) == [carrier.id.uuidString])
        #expect(metadata.tombstones(for: .tag).map(\.id) == [tag.id.uuidString])

        let reloaded = makeState(syncEnabled: true)
        #expect(!reloaded.tags.contains { $0.id == tag.id })
        #expect(reloaded.connections.allSatisfy { !$0.tagIds.contains(tag.id) })
    }

    @Test("A built-in tag cannot be deleted")
    func presetTagIsKept() throws {
        let state = makeState(syncEnabled: true)
        let preset = try #require(ConnectionTag.presets.first)
        let carrier = DatabaseConnection(name: "Carrier", type: .postgresql, tagIds: [preset.id])
        #expect(state.addConnection(carrier))

        #expect(state.deleteTag(preset.id) == false)

        #expect(state.tags.contains { $0.id == preset.id })
        #expect(state.connections.first?.tagIds == [preset.id])
        #expect(metadata.tombstones(for: .tag).isEmpty)
    }

    @Test("Handoff is offered for a saved connection until it is deleted, and never for the sample")
    func handoffFollowsTheLibrary() throws {
        let state = makeState(syncEnabled: false)
        let saved = DatabaseConnection(name: "Prod", type: .postgresql, host: "db.example.com", port: 5_432)
        #expect(state.addConnection(saved))
        let sampleId = try state.openSampleDatabase()
        let sample = try #require(state.connections.first { $0.id == sampleId })

        #expect(state.offersHandoff(for: saved))
        #expect(state.offersHandoff(for: sample) == false)
        #expect(state.isConnectionRemoved(saved.id) == false)

        state.removeConnections([saved.id])

        #expect(state.isConnectionRemoved(saved.id))
        #expect(state.offersHandoff(for: saved) == false)
    }

    @Test("A library that failed to load reports no connection as deleted")
    func unloadedLibraryDeletesNothing() throws {
        try Data("{ not json".utf8).write(to: fixture.connectionsFile)
        let state = makeState(syncEnabled: false)

        #expect(state.loadStatus == .failed)
        #expect(state.isConnectionRemoved(UUID()) == false)
    }

    // MARK: - Editing through the form

    @Test("Saving an edit keeps a favorite and a group set while the form was open")
    func saveKeepsChangesMadeWhileOpen() async throws {
        let state = makeState(syncEnabled: false)
        let group = ConnectionGroup(name: "Team")
        let stored = DatabaseConnection(name: "Prod", type: .postgresql, host: "db.example.com", port: 5_432)
        #expect(state.addGroup(group) == .applied)
        #expect(state.addConnection(stored))
        let viewModel = fixture.makeFormViewModel(editing: stored)

        state.setFavorite([stored.id], isFavorite: true)
        state.moveConnections([stored.id], toGroup: group.id)
        metadata.clearDirty(type: .connection)
        viewModel.port = "5433"
        let savedId = await viewModel.save(appState: state, secureStore: MockSecureStore())

        let saved = try #require(state.connections.first { $0.id == stored.id })
        #expect(savedId == stored.id)
        #expect(saved.isFavorite)
        #expect(saved.groupId == group.id)
        #expect(saved.port == 5_433)
        #expect(metadata.dirtyIds(for: .connection).contains(stored.id.uuidString))
    }

    @Test("Saving an untouched form writes nothing and marks nothing for sync")
    func untouchedSaveWritesNothing() async throws {
        let state = makeState(syncEnabled: false)
        let stored = DatabaseConnection(name: "Prod", type: .postgresql, host: "db.example.com", port: 5_432)
        #expect(state.addConnection(stored))
        metadata.clearDirty(type: .connection)
        let before = try Data(contentsOf: fixture.connectionsFile)

        let savedId = await fixture.makeFormViewModel(editing: stored)
            .save(appState: state, secureStore: MockSecureStore())

        #expect(savedId == stored.id)
        #expect(metadata.dirtyIds(for: .connection).isEmpty)
        #expect(try Data(contentsOf: fixture.connectionsFile) == before)
    }

    @Test("Saving a form whose connection was deleted meanwhile does not bring it back")
    func saveAfterDeleteDoesNotResurrect() async throws {
        let state = makeState(syncEnabled: false)
        let stored = DatabaseConnection(name: "Prod", type: .postgresql, host: "db.example.com", port: 5_432)
        #expect(state.addConnection(stored))
        let viewModel = fixture.makeFormViewModel(editing: stored)
        let secureStore = MockSecureStore()

        state.removeConnections([stored.id])
        viewModel.sshEnabled = true
        viewModel.sshHost = "bastion.example.com"
        viewModel.sshPassword = "secret"
        let savedId = await viewModel.save(appState: state, secureStore: secureStore)

        #expect(savedId == nil)
        #expect(viewModel.saveFailure == .removed(.connection))
        #expect(!state.connections.contains { $0.id == stored.id })
        #expect(try secureStore.retrieve(forKey: "com.TablePro.sshpassword.\(stored.id.uuidString)") == nil)
    }

    @Test("A group rename after a reorder keeps the new order")
    func groupEditKeepsReorder() throws {
        let state = makeState(syncEnabled: false)
        let first = ConnectionGroup(name: "First")
        let second = ConnectionGroup(name: "Second")
        #expect(state.addGroup(first) == .applied)
        #expect(state.addGroup(second) == .applied)
        let opened = try #require(state.groups.first { $0.id == first.id })

        state.reorderGroups([second.id, first.id])
        let edits = GroupFormEdits(name: "Renamed", color: opened.color, iconName: opened.iconName, parentId: opened.parentId)
        let outcome = state.mutateGroup(first.id) {
            $0 = edits.applied(to: $0, changedSince: GroupFormEdits(group: opened))
        }

        let saved = try #require(state.groups.first { $0.id == first.id })
        #expect(outcome == .applied)
        #expect(saved.name == "Renamed")
        #expect(saved.sortOrder == 1)
    }

    @Test("A tag rename keeps a color set after the sheet opened")
    func tagEditKeepsColor() throws {
        let state = makeState(syncEnabled: false)
        let tag = ConnectionTag(name: "staging", color: .orange)
        state.addTag(tag)

        #expect(state.mutateTag(tag.id) { $0.color = .purple } == .applied)
        let edits = TagFormEdits(name: "stage", color: tag.color)
        let outcome = state.mutateTag(tag.id) {
            $0 = edits.applied(to: $0, changedSince: TagFormEdits(tag: tag))
        }

        let saved = try #require(state.tags.first { $0.id == tag.id })
        #expect(outcome == .applied)
        #expect(saved.name == "stage")
        #expect(saved.color == .purple)
        #expect(state.mutateTag(UUID()) { $0.name = "Gone" } == .missing)
    }

    // MARK: - Saving secrets after the record

    @Test("An edit refused by an unloaded library leaves the bookmark, secrets and Documents untouched")
    func refusedEditWritesNothing() async throws {
        try Data("{ not json".utf8).write(to: fixture.connectionsFile)
        let state = makeState(syncEnabled: false)
        let stored = DatabaseConnection(
            name: "Warehouse",
            type: .duckdb,
            port: 0,
            database: "/private/var/shared/warehouse.duckdb"
        )
        let bookmark = Data("bookmark".utf8)
        fixture.bookmarkStore.save(bookmark, for: stored.id)
        let viewModel = fixture.makeFormViewModel(editing: stored)
        let secureStore = MockSecureStore()

        viewModel.newDatabaseName = "local"
        viewModel.createNewDatabase()
        viewModel.sshEnabled = true
        viewModel.sshHost = "bastion.example.com"
        viewModel.sshPassword = "secret"
        let savedId = await viewModel.save(appState: state, secureStore: secureStore)

        #expect(savedId == nil)
        #expect(viewModel.saveFailure == .libraryUnavailable(.connection))
        #expect(fixture.bookmarkStore.bookmark(for: stored.id) == bookmark)
        #expect(try secureStore.retrieve(forKey: "com.TablePro.sshpassword.\(stored.id.uuidString)") == nil)
        #expect(!FileManager.default.fileExists(atPath: fixture.documentsFile("local.duckdb").path))
    }

    @Test("A new connection refused by an unloaded library stores none of its secrets")
    func refusedAddWritesNoSecrets() async throws {
        try Data("{ not json".utf8).write(to: fixture.connectionsFile)
        let state = makeState(syncEnabled: false)
        let viewModel = fixture.makeFormViewModel()
        let secureStore = MockSecureStore()
        viewModel.host = "db.example.com"
        viewModel.sshEnabled = true
        viewModel.sshHost = "bastion.example.com"
        viewModel.sshPassword = "secret"
        let draftId = viewModel.buildConnection().id

        let savedId = await viewModel.save(appState: state, secureStore: secureStore)

        #expect(savedId == nil)
        #expect(viewModel.saveFailure == .libraryUnavailable(.connection))
        #expect(try secureStore.retrieve(forKey: "com.TablePro.sshpassword.\(draftId.uuidString)") == nil)
    }

    @Test("A new connection whose keychain write fails is added once, and saving again stores the secret")
    func keychainFailureRetryAddsOnce() async throws {
        let state = makeState(syncEnabled: false)
        let viewModel = fixture.makeFormViewModel()
        let secureStore = MockSecureStore()
        viewModel.host = "db.example.com"
        viewModel.sshEnabled = true
        viewModel.sshHost = "bastion.example.com"
        viewModel.sshPassword = "secret"
        secureStore.failNextStore = true

        let firstAttempt = await viewModel.save(appState: state, secureStore: secureStore)
        let firstFailure = viewModel.credentialError
        let addedId = try #require(state.connections.first?.id)
        let secondAttempt = await viewModel.save(appState: state, secureStore: secureStore)

        #expect(firstAttempt == nil)
        #expect(firstFailure != nil)
        #expect(secondAttempt == addedId)
        #expect(viewModel.credentialError == nil)
        #expect(state.connections.count == 1)
        #expect(try secureStore.retrieve(forKey: "com.TablePro.sshpassword.\(addedId.uuidString)") == "secret")
    }

    // MARK: - Group and tag sheets

    @Test("A group whose chosen parent moved inside it is not saved, and says why")
    func groupPlacementConflictIsReported() throws {
        let state = makeState(syncEnabled: false)
        let first = ConnectionGroup(name: "A")
        let second = ConnectionGroup(name: "B")
        #expect(state.addGroup(first) == .applied)
        #expect(state.addGroup(second) == .applied)
        let opened = try #require(state.groups.first { $0.id == first.id })

        #expect(state.mutateGroup(second.id) { $0.parentId = first.id } == .applied)
        let outcome = GroupFormEdits(name: "Renamed", color: opened.color, iconName: opened.iconName, parentId: second.id)
            .save(editing: opened, in: state)

        let failure = try #require(LibraryWriteFailure(outcome, kind: .group))
        #expect(outcome == .invalidPlacement)
        #expect(!failure.closesForm)
        #expect(state.groups.first { $0.id == first.id }?.name == "A")
    }

    @Test("A group or tag deleted while its sheet was open is reported as removed, and not brought back")
    func deletedGroupAndTagAreReported() throws {
        let state = makeState(syncEnabled: false)
        let group = ConnectionGroup(name: "Team")
        let tag = ConnectionTag(name: "staging", color: .orange)
        #expect(state.addGroup(group) == .applied)
        #expect(state.addTag(tag) == .applied)
        let openedGroup = try #require(state.groups.first { $0.id == group.id })

        state.deleteGroup(group.id)
        state.deleteTag(tag.id)
        let groupOutcome = GroupFormEdits(name: "Renamed", color: .blue, iconName: nil, parentId: nil)
            .save(editing: openedGroup, in: state)
        let tagOutcome = TagFormEdits(name: "stage", color: .orange).save(editing: tag, in: state)

        #expect(LibraryWriteFailure(groupOutcome, kind: .group) == .removed(.group))
        #expect(LibraryWriteFailure(tagOutcome, kind: .tag) == .removed(.tag))
        #expect(!state.groups.contains { $0.id == group.id })
        #expect(!state.tags.contains { $0.id == tag.id })
    }

    @Test("A new group and tag saved into an unloaded library are refused, and the sheet stays open")
    func refusedGroupAndTagKeepTheSheet() throws {
        try Data("{ not json".utf8).write(to: fixture.connectionsFile)
        let state = makeState(syncEnabled: false)

        let groupOutcome = GroupFormEdits(name: "Team", color: .blue, iconName: nil, parentId: nil).save(editing: nil, in: state)
        let tagOutcome = TagFormEdits(name: "prod", color: .red).save(editing: nil, in: state)

        let groupFailure = try #require(LibraryWriteFailure(groupOutcome, kind: .group))
        #expect(groupFailure == .libraryUnavailable(.group))
        #expect(!groupFailure.closesForm)
        #expect(LibraryWriteFailure(tagOutcome, kind: .tag) == .libraryUnavailable(.tag))
    }

    // MARK: - Database file paths

    @Test("A sync merge the library could not save reports so until a save goes through")
    func unsavedSyncMergeIsReported() throws {
        let state = makeState(syncEnabled: false)
        let original = DatabaseConnection(name: "Orders", type: .postgresql)
        #expect(state.addConnection(original))
        var renamed = original
        renamed.name = "Renamed"

        // A folder that takes no new file fails the write and keeps the file, so the next write still answers for it.
        try whileLocked(fixture.coreConnectionsFile.deletingLastPathComponent()) {
            #expect(!state.applySyncedConnections([renamed]))
            #expect(!state.applySyncedConnections([renamed]))
        }

        #expect(state.applySyncedConnections([renamed]))
        let reloaded = try JSONDecoder().decode([DatabaseConnection].self, from: Data(contentsOf: fixture.connectionsFile))
        #expect(reloaded.map(\.name) == ["Renamed"])
    }

    @Test("An older build's SSL require keeps its spelling through a library save")
    func legacySSLRequireSurvivesASave() throws {
        let legacy = """
        [{"id":"\(UUID().uuidString)","name":"Orders","type":"PostgreSQL","host":"db.example.com","port":5432,
          "username":"app","database":"orders","sslEnabled":true,"sslConfiguration":{"mode":"require"}}]
        """
        try Data(legacy.utf8).write(to: fixture.connectionsFile)

        let state = makeState(syncEnabled: false)
        #expect(state.connections.first?.sslConfiguration?.isLegacyRequire == true)
        #expect(state.addConnection(DatabaseConnection(name: "Other", type: .mysql)))

        let stored = try #require(
            try JSONSerialization.jsonObject(with: Data(contentsOf: fixture.connectionsFile)) as? [[String: Any]]
        )
        let ssl = try #require(stored.first?["sslConfiguration"] as? [String: Any])
        #expect(ssl["mode"] as? String == "require")
    }

    @Test("Stored file paths load and save exactly as written, and nothing is marked for sync")
    func storedPathsAreNeverRewritten() throws {
        try Data().write(to: fixture.documentsFile("notes.db"))
        let earlier = DatabaseConnection(
            name: "Notes",
            type: .sqlite,
            port: 0,
            database: fixture.earlierContainerPath(to: "notes.db")
        )
        let otherDevice = DatabaseConnection(
            name: "Other",
            type: .sqlite,
            port: 0,
            database: fixture.otherInstallContainerPath(to: "notes.db")
        )
        let mac = DatabaseConnection(name: "Mac", type: .sqlite, port: 0, database: "/Users/mac/Documents/app.db")
        let stored = try JSONEncoder().encode([earlier, otherDevice, mac])
        try stored.write(to: fixture.connectionsFile)

        let state = makeState(syncEnabled: true)
        let added = DatabaseConnection(
            name: "Orders",
            type: .sqlite,
            port: 0,
            database: fixture.earlierContainerPath(to: "orders.db")
        )
        #expect(state.addConnection(added))

        #expect(state.connections.map(\.database) == [earlier, otherDevice, mac, added].map(\.database))
        let reloaded = try JSONDecoder().decode(
            [DatabaseConnection].self,
            from: Data(contentsOf: fixture.connectionsFile)
        )
        #expect(reloaded.map(\.database) == [earlier, otherDevice, mac, added].map(\.database))
        #expect(metadata.dirtyIds(for: .connection) == [added.id.uuidString])
    }

    @Test("Launching records the container the app runs in")
    func launchRecordsTheContainer() {
        _ = makeState(syncEnabled: false)

        let currentId = fixture.documentsDirectory.deletingLastPathComponent().lastPathComponent
        #expect(fixture.containerHistory.containerIds.contains(currentId))
    }

    @Test("Testing a database that does not exist yet, then saving, creates it once")
    func testThenSaveCreatesOnce() async throws {
        let state = makeState(syncEnabled: false)
        let viewModel = fixture.makeFormViewModel()
        viewModel.type = .sqlite
        viewModel.newDatabaseName = "scratch"
        viewModel.createNewDatabase()

        await viewModel.testConnection(appState: state)
        #expect(viewModel.testResult?.success == true)
        #expect(!FileManager.default.fileExists(atPath: fixture.documentsFile("scratch.db").path))

        let savedId = await viewModel.save(appState: state, secureStore: MockSecureStore())

        #expect(savedId != nil)
        #expect(viewModel.fileError == nil)
        #expect(FileManager.default.fileExists(atPath: fixture.documentsFile("scratch.db").path))
        #expect(state.connections.first { $0.id == savedId }?.database == fixture.documentsFile("scratch.db").path)
    }

    @Test("Testing a database that does not exist yet, then cancelling, leaves nothing in Documents")
    func testThenCancelLeavesNothing() async throws {
        let state = makeState(syncEnabled: false)
        let viewModel = fixture.makeFormViewModel()
        viewModel.type = .duckdb
        viewModel.newDatabaseName = "analytics"
        viewModel.createNewDatabase()

        await viewModel.testConnection(appState: state)

        #expect(viewModel.testResult?.success == true)
        #expect(try FileManager.default.contentsOfDirectory(atPath: fixture.documentsDirectory.path).isEmpty)
        #expect(state.connections.isEmpty)
    }

    @Test("A bookmarked DuckDB connection switched to a new file loses its bookmark")
    func switchingToADocumentsFileDropsTheBookmark() async throws {
        let state = makeState(syncEnabled: false)
        let stored = DatabaseConnection(
            name: "Warehouse",
            type: .duckdb,
            port: 0,
            database: "/private/var/shared/warehouse.duckdb"
        )
        #expect(state.addConnection(stored))
        fixture.bookmarkStore.save(Data("bookmark".utf8), for: stored.id)
        let viewModel = fixture.makeFormViewModel(editing: stored)

        viewModel.newDatabaseName = "local"
        viewModel.createNewDatabase()
        let savedId = await viewModel.save(appState: state, secureStore: MockSecureStore())

        #expect(savedId == stored.id)
        #expect(fixture.bookmarkStore.bookmark(for: stored.id) == nil)
        #expect(state.connections.first { $0.id == stored.id }?.database == fixture.documentsFile("local.duckdb").path)
        #expect(FileManager.default.fileExists(atPath: fixture.documentsFile("local.duckdb").path))
    }

    // MARK: - Pasted SSH keys

    private let keyMarker = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmU"

    private func legacyKey(for id: UUID) -> String {
        "-----BEGIN OPENSSH PRIVATE KEY-----\n\(keyMarker)\(id.uuidString)\n-----END OPENSSH PRIVATE KEY-----"
    }

    private func writeLegacyLibrary(id: UUID) throws -> Data {
        try writeLegacyLibrary(ids: [id])
    }

    private func writeLegacyLibrary(ids: [UUID]) throws -> Data {
        let connections = ids.map { id in
            DatabaseConnection(
                id: id,
                name: "Bastion",
                type: .postgresql,
                host: "10.0.0.5",
                sshEnabled: true,
                sshConfiguration: SSHConfiguration(
                    host: "bastion.example.com",
                    username: "deploy",
                    authMethod: .privateKey
                )
            )
        }
        let encoded = try JSONEncoder().encode(connections)
        var entries = try #require(JSONSerialization.jsonObject(with: encoded) as? [[String: Any]])
        for index in entries.indices {
            var ssh = try #require(entries[index]["sshConfiguration"] as? [String: Any])
            ssh["privateKeyData"] = legacyKey(for: ids[index])
            entries[index]["sshConfiguration"] = ssh
        }
        let legacy = try JSONSerialization.data(withJSONObject: entries)
        try legacy.write(to: fixture.connectionsFile)
        return legacy
    }

    private func keysInFile() throws -> [UUID: String] {
        PastedSSHKeyMigration.pendingKeys(inLibraryFile: try Data(contentsOf: fixture.connectionsFile))
    }

    private func fileNumber() throws -> Int {
        let attributes = try FileManager.default.attributesOfItem(atPath: fixture.connectionsFile.path)
        return try #require(attributes[.systemFileNumber] as? Int)
    }

    @Test("A key pasted on an older build moves into the secure store and out of the file, without a sync upload")
    func legacyKeyMoves() throws {
        let id = UUID()
        _ = try writeLegacyLibrary(id: id)
        let store = MockSecureStore()

        let state = makeState(syncEnabled: true, secureStore: store)

        #expect(state.loadStatus == .ready)
        #expect(state.connections.map(\.id) == [id])
        let stored = try #require(try store.retrieve(forKey: "com.TablePro.sshkeydata.\(id.uuidString)"))
        #expect(stored.contains(keyMarker))
        let rewritten = try #require(String(data: Data(contentsOf: fixture.connectionsFile), encoding: .utf8))
        #expect(!rewritten.contains("privateKeyData"))
        #expect(!rewritten.contains(keyMarker))
        #expect(metadata.dirtyIds(for: .connection).isEmpty)
    }

    @Test("A key in a connection this build cannot read moves into the secure store and out of the file")
    func unreadableConnectionKeyMoves() throws {
        let id = UUID()
        let unreadable: [String: Any] = [
            "id": id.uuidString,
            "name": "Unreadable",
            "sshConfiguration": ["privateKeyData": legacyKey(for: id)]
        ]
        try JSONSerialization.data(withJSONObject: [unreadable]).write(to: fixture.connectionsFile)
        let store = MockSecureStore()

        let state = makeState(syncEnabled: false, secureStore: store)

        #expect(state.loadStatus == .ready)
        #expect(try store.retrieve(forKey: "com.TablePro.sshkeydata.\(id.uuidString)")?.contains(keyMarker) == true)
        let rows = try #require(
            try JSONSerialization.jsonObject(with: Data(contentsOf: fixture.connectionsFile)) as? [NSDictionary]
        )
        #expect(rows.compactMap { $0["id"] as? String } == [id.uuidString])
        #expect(!(try String(contentsOf: fixture.connectionsFile, encoding: .utf8)).contains(keyMarker))
        let backupURL = fixture.connectionsFile.appendingPathExtension("backup")
        #expect(!(try String(contentsOf: backupURL, encoding: .utf8)).contains(keyMarker))
    }

    @Test("A key moved into the secure store leaves no copy in the backup or in a damaged file kept beside it")
    func movedKeyLeavesNoBackupCopy() throws {
        let legacy = try writeLegacyLibrary(id: UUID())
        let backupURL = fixture.connectionsFile.appendingPathExtension("backup")
        let damagedURL = fixture.connectionsFile.appendingPathExtension("unreadable")
        try legacy.prefix(legacy.count - 1).write(to: damagedURL)

        _ = makeState(syncEnabled: false, secureStore: MockSecureStore())

        #expect(!FileManager.default.fileExists(atPath: damagedURL.path))

        #expect(!(try String(contentsOf: backupURL, encoding: .utf8)).contains(keyMarker))
        #expect(try Data(contentsOf: backupURL) == Data(contentsOf: fixture.connectionsFile))
    }

    @Test("A key stays in the file, through later edits too, while the backup that holds it cannot be dropped")
    func keyWaitsForTheBackupToGo() throws {
        let legacy = try writeLegacyLibrary(id: UUID())
        let backupURL = fixture.connectionsFile.appendingPathExtension("backup")
        try FileManager.default.createDirectory(at: backupURL, withIntermediateDirectories: true)
        let pinned = backupURL.appendingPathComponent("pinned")
        try Data(keyMarker.utf8).write(to: pinned)
        try FileManager.default.setAttributes([.immutable: true], ofItemAtPath: pinned.path)
        defer { try? FileManager.default.setAttributes([.immutable: false], ofItemAtPath: pinned.path) }
        let store = MockSecureStore()

        let first = makeState(syncEnabled: false, secureStore: store)
        #expect(first.loadStatus == .ready)
        #expect(try Data(contentsOf: fixture.connectionsFile) == legacy)
        _ = first.addConnection(DatabaseConnection(name: "New", type: .mysql))
        #expect(try Data(contentsOf: fixture.connectionsFile) == legacy)

        try FileManager.default.setAttributes([.immutable: false], ofItemAtPath: pinned.path)
        _ = makeState(syncEnabled: false, secureStore: store)

        #expect(!(try String(contentsOf: fixture.connectionsFile, encoding: .utf8)).contains(keyMarker))
        #expect(!(try String(contentsOf: backupURL, encoding: .utf8)).contains(keyMarker))
    }

    @Test("A migrated file is left alone on the next launch")
    func secondLaunchWritesNothing() throws {
        _ = try writeLegacyLibrary(id: UUID())
        let store = MockSecureStore()
        _ = makeState(syncEnabled: true, secureStore: store)
        let migrated = try Data(contentsOf: fixture.connectionsFile)
        let migratedFile = try fileNumber()

        let relaunched = makeState(syncEnabled: true, secureStore: store)

        #expect(relaunched.loadStatus == .ready)
        #expect(try Data(contentsOf: fixture.connectionsFile) == migrated)
        #expect(try fileNumber() == migratedFile)
    }

    @Test("A key the store already holds for that connection is kept over the file's copy")
    func existingStoredKeyWins() throws {
        let id = UUID()
        _ = try writeLegacyLibrary(id: id)
        let store = MockSecureStore()
        store.seed("com.TablePro.sshkeydata.\(id.uuidString)", "KEY FROM ANOTHER DEVICE")

        let state = makeState(syncEnabled: false, secureStore: store)

        #expect(state.loadStatus == .ready)
        #expect(try store.retrieve(forKey: "com.TablePro.sshkeydata.\(id.uuidString)") == "KEY FROM ANOTHER DEVICE")
        #expect(!(try String(contentsOf: fixture.connectionsFile, encoding: .utf8)).contains(keyMarker))
    }

    @Test("A key the store refuses stays in the file, and the library still loads and takes writes")
    func refusedKeyStaysInFile() throws {
        let id = UUID()
        let legacy = try writeLegacyLibrary(id: id)
        let store = MockSecureStore()
        store.refusesStores = true

        let state = makeState(syncEnabled: true, secureStore: store)

        #expect(state.loadStatus == .ready)
        #expect(state.connections.map(\.id) == [id])
        #expect(try Data(contentsOf: fixture.connectionsFile) == legacy)
        #expect(try store.retrieve(forKey: "com.TablePro.sshkeydata.\(id.uuidString)") == nil)
        #expect(metadata.dirtyIds(for: .connection).isEmpty)
    }

    @Test("A key still waiting for the store survives a later library write and moves on the next launch")
    func waitingKeySurvivesWrites() throws {
        let id = UUID()
        _ = try writeLegacyLibrary(id: id)
        let store = MockSecureStore()
        store.refusesStores = true
        let state = makeState(syncEnabled: false, secureStore: store)
        let added = DatabaseConnection(name: "New", type: .mysql)

        #expect(state.addConnection(added))

        #expect(try keysInFile() == [id: legacyKey(for: id)])
        let written = try JSONDecoder().decode([DatabaseConnection].self, from: Data(contentsOf: fixture.connectionsFile))
        #expect(written.map(\.id) == [id, added.id])

        store.refusesStores = false
        let relaunched = makeState(syncEnabled: false, secureStore: store)

        #expect(relaunched.loadStatus == .ready)
        #expect(try store.retrieve(forKey: "com.TablePro.sshkeydata.\(id.uuidString)") == legacyKey(for: id))
        #expect(try keysInFile().isEmpty)
        #expect(!(try String(contentsOf: fixture.connectionsFile, encoding: .utf8)).contains(keyMarker))
    }

    @Test("Deleting a connection takes its waiting key out of the file")
    func deletingDropsWaitingKey() throws {
        let kept = UUID()
        let deleted = UUID()
        _ = try writeLegacyLibrary(ids: [kept, deleted])
        let store = MockSecureStore()
        store.refusesStores = true
        let state = makeState(syncEnabled: false, secureStore: store)

        state.removeConnections([deleted])

        #expect(try keysInFile() == [kept: legacyKey(for: kept)])
    }

    @Test("Keys the store takes leave the file while a refused one stays")
    func partialMoveKeepsRefusedKey() throws {
        let ids = [UUID(), UUID()].sorted { $0.uuidString < $1.uuidString }
        _ = try writeLegacyLibrary(ids: ids)
        let store = MockSecureStore()
        store.failNextStore = true

        let state = makeState(syncEnabled: true, secureStore: store)

        #expect(state.loadStatus == .ready)
        #expect(try keysInFile() == [ids[0]: legacyKey(for: ids[0])])
        #expect(try store.retrieve(forKey: "com.TablePro.sshkeydata.\(ids[1].uuidString)") == legacyKey(for: ids[1]))
        #expect(metadata.dirtyIds(for: .connection).isEmpty)
    }

    @Test("A save the library does not write leaves the record and its secrets as they were, and says so")
    func unwrittenSaveWritesNoSecret() async throws {
        let secureStore = MockSecureStore()
        let state = makeState(syncEnabled: false, secureStore: secureStore)
        let original = DatabaseConnection(name: "Orders", type: .postgresql, host: "a.example.com", port: 5_432)
        #expect(state.addConnection(original))
        let form = fixture.makeFormViewModel(editing: original)
        form.host = "b.example.com"
        form.password = "for-b"
        let folder = fixture.coreConnectionsFile.deletingLastPathComponent()
        try FileManager.default.setAttributes([.immutable: true], ofItemAtPath: folder.path)
        let saved = await form.save(appState: state, secureStore: secureStore)
        try FileManager.default.setAttributes([.immutable: false], ofItemAtPath: folder.path)

        #expect(saved == nil)
        #expect(form.saveFailure == .notWritten(.connection))
        #expect(state.connections.first?.host == "a.example.com")
        #expect(try secureStore.retrieve(forKey: ConnectionSecretKind.password.account(for: original.id)) == nil)
    }

    @Test("A duplicate the library does not write adds no copy and no secrets, and says why")
    func unwrittenDuplicateIsReported() throws {
        let secureStore = MockSecureStore()
        let state = makeState(syncEnabled: false, secureStore: secureStore)
        let shown = DatabaseConnection(name: "Orders", type: .postgresql, host: "a.example.com", port: 5_432)
        #expect(state.addConnection(shown))
        try secureStore.store("secret", forKey: ConnectionSecretKind.password.account(for: shown.id))
        let folder = fixture.coreConnectionsFile.deletingLastPathComponent()
        try FileManager.default.setAttributes([.immutable: true], ofItemAtPath: folder.path)
        let outcome = state.duplicateConnection(shown.id)
        try FileManager.default.setAttributes([.immutable: false], ofItemAtPath: folder.path)

        #expect(outcome == .notWritten)
        #expect(LibraryWriteFailure(outcome, kind: .connection) == .notWritten(.connection))
        #expect(state.connections.map(\.id) == [shown.id])
        #expect(LibraryWriteFailure(state.duplicateConnection(UUID()), kind: .connection) == .removed(.connection))
    }

    @Test("Duplicate copies the record as stored now, with the secrets it holds now")
    func duplicateCopiesTheStoredRecord() throws {
        let secureStore = MockSecureStore()
        let state = makeState(syncEnabled: false, secureStore: secureStore)
        let shown = DatabaseConnection(name: "Orders", type: .postgresql, host: "a.example.com", port: 5_432)
        #expect(state.addConnection(shown))
        #expect(state.mutateConnection(shown.id) { $0.host = "b.example.com" } == .applied)
        try secureStore.store("for-b", forKey: ConnectionSecretKind.password.account(for: shown.id))

        #expect(state.duplicateConnection(shown.id) == .applied)

        let copy = try #require(state.connections.first { $0.id != shown.id })
        #expect(copy.host == "b.example.com")
        #expect(try secureStore.retrieve(forKey: ConnectionSecretKind.password.account(for: copy.id)) == "for-b")
    }
}

@MainActor
private final class WidgetWriteCounter {
    var total = 0
}
