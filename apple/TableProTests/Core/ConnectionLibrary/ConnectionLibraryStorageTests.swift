//
//  ConnectionLibraryStorageTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProSSHConfig
import TableProSSHTransport
import TableProSyncTransport
import Testing

@MainActor
struct ConnectionLibraryStorageTests {
    private let suite: EphemeralDefaults
    private var defaults: UserDefaults { suite.defaults }
    private let fileURL: URL
    private let appEvents: AppEvents
    private let storage: ConnectionStorage
    private let groupStorage: GroupStorage
    // The system keychain is out of reach in a test host, so a store stamped through it reads back
    // untrusted and the migration's trust assertion would turn on the environment.
    private let integrity: ConnectionStoreIntegrity

    init() throws {
        let unique = UUID().uuidString
        let ephemeral = try EphemeralDefaults()
        let suiteDefaults = ephemeral.defaults
        let tracker = SyncJournalRecorder()
        let storeURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-tests")
            .appendingPathComponent("library-connections_\(unique)", isDirectory: true)
            .appendingPathComponent("connections.json")
        try? FileManager.default.createDirectory(
            at: storeURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        let events = AppEvents()
        let storeIntegrity = ConnectionStoreIntegrity(keySource: StoredIntegrityKeySource(store: InMemoryKeychain()))
        let connectionStorage = ConnectionStorage(
            fileURL: storeURL,
            userDefaults: suiteDefaults,
            syncJournal: tracker.journal,
            appEvents: events,
            integrity: storeIntegrity
        )
        integrity = storeIntegrity
        suite = ephemeral
        fileURL = storeURL
        appEvents = events
        storage = connectionStorage
        groupStorage = GroupStorage(
            syncJournal: tracker.journal,
            connectionStorage: connectionStorage,
            appEvents: events
        )
    }

    // MARK: - Connections

    @Test("A mutation changes only its field and announces the change once")
    func mutationKeepsOtherFields() {
        let prod = DatabaseConnection(name: "Prod", type: .postgresql)
        storage.addConnection(prod)
        #expect(storage.updateSafeModeLevel(.readOnly, for: prod.id))
        var announcements: [UUID?] = []
        let subscription = appEvents.connectionUpdated.sink { announcements.append($0) }

        #expect(storage.mutateConnections(ids: [prod.id]) { $0.isFavorite = true })

        let stored = storage.loadConnection(id: prod.id)
        #expect(stored?.isFavorite == true)
        #expect(stored?.preferredSafeModeLevel == .readOnly)
        #expect(announcements == [prod.id])
        subscription.cancel()
    }

    @Test("A mutation that changes nothing writes and announces nothing")
    func noOpMutation() {
        let prod = DatabaseConnection(name: "Prod", type: .postgresql)
        storage.addConnection(prod)
        var announcements = 0
        let subscription = appEvents.connectionUpdated.sink { _ in announcements += 1 }

        #expect(storage.mutateConnections(ids: [prod.id]) { $0.name = "Prod" })

        #expect(announcements == 0)
        subscription.cancel()
    }

    @Test("A mutation that only respells the file a setting was given for is saved")
    func respelledFileAccessPathIsSaved() {
        let composed = "/data/caf\u{E9}.duckdb"
        let decomposed = "/data/cafe\u{301}.duckdb"
        let sales = DatabaseConnection(
            name: "Sales",
            type: .duckdb,
            additionalFields: [
                "duckdbFilePath": decomposed,
                "duckdbMode": "local",
                "duckdbAllowFileAccess": "true",
                "duckdbFileAccessPath": composed
            ]
        )
        storage.addConnection(sales)
        var announcements: [UUID?] = []
        let subscription = appEvents.connectionUpdated.sink { announcements.append($0) }

        #expect(storage.mutateConnections(ids: [sales.id]) { $0.additionalFields["duckdbFileAccessPath"] = decomposed })

        let reopened = ConnectionStorage(
            fileURL: fileURL,
            userDefaults: defaults,
            syncJournal: SyncJournalRecorder().journal,
            appEvents: AppEvents(),
            integrity: integrity
        )
        let stored = reopened.loadConnection(id: sales.id)?.additionalFields["duckdbFileAccessPath"]
        #expect(stored.map { Array($0.utf8) } == Array(decomposed.utf8))
        #expect(announcements == [sales.id])
        subscription.cancel()
    }

    @Test("A new connection goes to the end of its group")
    func addAppendsToGroup() {
        let groupId = UUID()
        var first = DatabaseConnection(name: "Zeta", type: .mysql)
        first.groupId = groupId
        var second = DatabaseConnection(name: "Alpha", type: .mysql)
        second.groupId = groupId
        let elsewhere = DatabaseConnection(name: "Loose", type: .mysql)

        storage.addConnection(first)
        storage.addConnection(elsewhere)
        storage.addConnection(second)

        let stored = storage.loadConnections()
        #expect(stored.first { $0.id == first.id }?.sortOrder == 0)
        #expect(stored.first { $0.id == second.id }?.sortOrder == 1)
        #expect(stored.first { $0.id == elsewhere.id }?.sortOrder == 0)
    }

    @Test("Moving before a sibling renumbers that group in the new order")
    func moveBeforeRenumbers() {
        let a = DatabaseConnection(name: "A", type: .mysql)
        let b = DatabaseConnection(name: "B", type: .mysql)
        let c = DatabaseConnection(name: "C", type: .mysql)
        for connection in [a, b, c] {
            storage.addConnection(connection)
        }

        #expect(storage.moveConnections([c.id], toGroup: nil, before: a.id, groups: []))

        let order = LibrarySorting.sorted(storage.loadConnections(), mode: .manual).map(\.id)
        #expect(order == [c.id, a.id, b.id])
    }

    @Test("A connection pointing at a deleted group counts as ungrouped when moving")
    func orphanIsUngrouped() {
        var orphan = DatabaseConnection(name: "Orphan", type: .mysql, sortOrder: 7)
        orphan.groupId = UUID()
        storage.addConnection(orphan)
        let moving = DatabaseConnection(name: "Moving", type: .mysql)
        storage.addConnection(moving)
        let groupId = UUID()
        #expect(storage.mutateConnections(ids: [moving.id]) { $0.groupId = groupId })

        #expect(storage.moveConnections([moving.id], toGroup: nil, before: nil, groups: [ConnectionGroup(id: groupId, name: "Group")]))

        let stored = storage.loadConnection(id: moving.id)
        #expect(stored?.groupId == nil)
        #expect((stored?.sortOrder ?? 0) > 0)
    }

    @Test("A duplicate is placed right after its source")
    func duplicateFollowsSource() throws {
        let a = DatabaseConnection(name: "A", type: .mysql)
        let b = DatabaseConnection(name: "B", type: .mysql)
        storage.addConnection(a)
        storage.addConnection(b)

        let copy = try #require(storage.duplicateConnection(a))

        let order = LibrarySorting.sorted(storage.loadConnections(), mode: .manual).map(\.id)
        #expect(order == [a.id, copy.id, b.id])
    }

    @Test("Numbering an older store keeps it signed, so its password sources still run")
    func migrationKeepsStoreTrusted() {
        let first = DatabaseConnection(name: "First", type: .mysql, sortOrder: 0)
        let second = DatabaseConnection(name: "Second", type: .mysql, sortOrder: 0)
        #expect(storage.saveConnections([first, second]))
        #expect(storage.storeIsTrusted)

        let migrating = ConnectionStorage(fileURL: fileURL, userDefaults: defaults, integrity: integrity)
        #expect(migrating.loadConnections().map(\.sortOrder) == [0, 1])

        let relaunched = ConnectionStorage(fileURL: fileURL, userDefaults: defaults, integrity: integrity)
        _ = relaunched.loadConnections()
        #expect(relaunched.storeIsTrusted)
    }

    private func tunnelled(host: String = "db") -> DatabaseConnection {
        DatabaseConnection(
            name: "Tunnel",
            type: .mysql,
            sshConfig: SSHConfiguration(enabled: true, host: host, authMethod: .sshAgent)
        )
    }

    private func dialedRoute(for connection: DatabaseConnection) -> DialedSSHRoute {
        DialedSSHRoute(
            input: connection.resolvedSSHConfig.publishedRouteInput,
            hops: [.init(id: UUID(), alias: "bastion", host: "b.example", port: 22, username: "jump")],
            target: .init(alias: "db", host: "10.0.0.5", port: 22, username: "deploy")
        )
    }

    @Test("A connect stores the route it dialed, published by this Mac")
    func connectStoresTheDialedRoute() {
        let connection = tunnelled()
        storage.addConnection(connection)

        #expect(storage.recordDialedSSHRoute(dialedRoute(for: connection), for: connection.id) { $0 })

        let stored = storage.loadConnection(id: connection.id)?.sshRoute
        #expect(stored?.target.host == "10.0.0.5")
        #expect(stored?.publisher == storage.sshRoutePublisherId)
    }

    @Test("A route dialed from settings other than the stored ones is not kept")
    func routeFromOtherSettingsIsSkipped() {
        let connection = tunnelled()
        storage.addConnection(connection)

        storage.recordDialedSSHRoute(dialedRoute(for: tunnelled(host: "draft")), for: connection.id) { $0 }

        #expect(storage.loadConnection(id: connection.id)?.sshRoute == nil)
    }

    @Test("Recording a route leaves a store changed outside TablePro untrusted")
    func routeWriteKeepsTamperedStoreUntrusted() throws {
        let connection = tunnelled()
        #expect(storage.saveConnections([connection]))
        var data = try Data(contentsOf: fileURL)
        data.append(contentsOf: Array(" ".utf8))
        try data.write(to: fileURL)

        let reopened = ConnectionStorage(fileURL: fileURL, userDefaults: defaults, integrity: integrity)
        _ = reopened.loadConnections()
        #expect(!reopened.storeIsTrusted)

        reopened.recordDialedSSHRoute(dialedRoute(for: connection), for: connection.id) { $0 }

        let relaunched = ConnectionStorage(fileURL: fileURL, userDefaults: defaults, integrity: integrity)
        _ = relaunched.loadConnections()
        #expect(relaunched.loadConnection(id: connection.id)?.sshRoute != nil)
        #expect(!relaunched.storeIsTrusted)
    }

    @Test("Only a group whose connections are all unranked is numbered, in the order the list already showed")
    func numbersOnlyUnrankedGroups() {
        let groupId = UUID()
        var groupedFirst = DatabaseConnection(name: "G1", type: .mysql, sortOrder: 0)
        groupedFirst.groupId = groupId
        var groupedSecond = DatabaseConnection(name: "G2", type: .mysql, sortOrder: 0)
        groupedSecond.groupId = groupId
        let rankedFirst = DatabaseConnection(name: "L1", type: .mysql, sortOrder: 0)
        let rankedSecond = DatabaseConnection(name: "L2", type: .mysql, sortOrder: 3)
        var alone = DatabaseConnection(name: "Alone", type: .mysql, sortOrder: 0)
        alone.groupId = UUID()

        let numbered = ConnectionStorage.numberingUnrankedGroups(
            [groupedSecond, rankedFirst, groupedFirst, rankedSecond, alone]
        )

        #expect(numbered.map(\.sortOrder) == [1, 0, 0, 3, 0])
    }

    // MARK: - Groups

    @Test("A new group goes to the end of its parent")
    func addGroupAppends() throws {
        let first = ConnectionGroup(name: "Zeta")
        let second = ConnectionGroup(name: "Alpha")
        try groupStorage.addGroup(first)
        try groupStorage.addGroup(second)

        #expect(groupStorage.group(for: first.id)?.sortOrder == 0)
        #expect(groupStorage.group(for: second.id)?.sortOrder == 1)
    }

    @Test("Moving a group before a sibling renumbers the siblings")
    func moveGroupBefore() throws {
        let a = ConnectionGroup(name: "A")
        let b = ConnectionGroup(name: "B")
        let c = ConnectionGroup(name: "C")
        for group in [a, b, c] {
            try groupStorage.addGroup(group)
        }

        try groupStorage.moveGroups([c.id], toParent: nil, before: a.id)

        let graph = LibraryGroupGraph(groups: groupStorage.loadGroups())
        #expect(graph.sortedChildIds(of: nil, mode: .manual) == [c.id, a.id, b.id])
    }

    @Test("Moving a group under another nests it and refuses a move past the cap")
    func moveGroupNests() throws {
        let one = ConnectionGroup(name: "One")
        let two = ConnectionGroup(name: "Two", parentId: one.id)
        let three = ConnectionGroup(name: "Three", parentId: two.id)
        let moving = ConnectionGroup(name: "Moving")
        for group in [one, two, three, moving] {
            try groupStorage.addGroup(group)
        }

        try groupStorage.moveGroups([moving.id], toParent: one.id, before: nil)
        #expect(groupStorage.group(for: moving.id)?.parentId == one.id)

        #expect(throws: GroupStorageError.depthExceeded) {
            try groupStorage.moveGroups([moving.id], toParent: three.id, before: nil)
        }
    }

    @Test("Moving a group next to one with the same name is refused")
    func moveGroupDuplicateName() throws {
        let parent = ConnectionGroup(name: "Parent")
        let existing = ConnectionGroup(name: "Staging", parentId: parent.id)
        let moving = ConnectionGroup(name: "staging")
        for group in [parent, existing, moving] {
            try groupStorage.addGroup(group)
        }

        #expect(throws: GroupStorageError.duplicateName("staging")) {
            try groupStorage.moveGroups([moving.id], toParent: parent.id, before: nil)
        }
    }

    @Test("Renaming a group keeps the fields a stale copy would have overwritten")
    func mutateGroupKeepsColor() throws {
        let group = ConnectionGroup(name: "Dev", color: .green)
        try groupStorage.addGroup(group)
        try groupStorage.mutateGroup(id: group.id) { $0.color = .red }

        try groupStorage.mutateGroup(id: group.id) { $0.name = "Development" }

        #expect(groupStorage.group(for: group.id)?.name == "Development")
        #expect(groupStorage.group(for: group.id)?.color == .red)
    }

    @Test("A group nested past the cap by sync is still found for delete")
    func deleteReachesDeepGroups() throws {
        let one = ConnectionGroup(name: "1")
        let two = ConnectionGroup(name: "2", parentId: one.id)
        let three = ConnectionGroup(name: "3", parentId: two.id)
        let four = ConnectionGroup(name: "4", parentId: three.id)
        let five = ConnectionGroup(name: "5", parentId: four.id)
        #expect(groupStorage.saveGroups([one, two, three, four, five]))

        #expect(groupStorage.deleteGroup(one))

        #expect(groupStorage.loadGroups().isEmpty)
    }
}
