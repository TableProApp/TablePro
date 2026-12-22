import Foundation
import SwiftUI
import TableProDatabase
@testable import TableProMobile
@testable import TableProModels
import TableProSSHTransport
import TableProTestSupport
import Testing

@Suite("Connection redial detection")
struct ConnectionRedialTests {
    private func connection() -> DatabaseConnection {
        DatabaseConnection(
            name: "Prod",
            type: .postgresql,
            host: "db.example.com",
            port: 5_432,
            username: "app",
            database: "app"
        )
    }

    @Test("Reordering, renaming, grouping, tagging and an environment do not count as a redial")
    func presentationChangesKeepTheSession() {
        let original = connection()

        var renamed = original
        renamed.name = "Production"
        #expect(renamed.dialsTheSameWay(as: original))

        var reordered = original
        reordered.sortOrder = 7
        #expect(reordered.dialsTheSameWay(as: original))

        var grouped = original
        grouped.groupId = UUID()
        #expect(grouped.dialsTheSameWay(as: original))

        var tagged = original
        tagged.tagIds = [UUID()]
        #expect(tagged.dialsTheSameWay(as: original))

        var coloured = original
        coloured.color = .red
        #expect(coloured.dialsTheSameWay(as: original))

        var labelled = original
        labelled.additionalFields[ConnectionEnvironment.fieldKey] = ConnectionEnvironment.production.rawValue
        #expect(labelled.dialsTheSameWay(as: original))
    }

    @Test("Anything that changes where or how the app dials counts as a redial")
    func dialingChangesDropTheSession() {
        let original = connection()

        var rehosted = original
        rehosted.host = "replica.example.com"
        #expect(!rehosted.dialsTheSameWay(as: original))

        var reported = original
        reported.port = 5_433
        #expect(!reported.dialsTheSameWay(as: original))

        var reuser = original
        reuser.username = "readonly"
        #expect(!reuser.dialsTheSameWay(as: original))

        var redatabase = original
        redatabase.database = "analytics"
        #expect(!redatabase.dialsTheSameWay(as: original))

        var retyped = original
        retyped.type = .mysql
        #expect(!retyped.dialsTheSameWay(as: original))

        var tunnelled = original
        tunnelled.sshEnabled = true
        #expect(!tunnelled.dialsTheSameWay(as: original))

        var secured = original
        secured.sslEnabled = true
        #expect(!secured.dialsTheSameWay(as: original))

        var refielded = original
        refielded.additionalFields = ["schema": "reporting"]
        #expect(!refielded.dialsTheSameWay(as: original))

        var sampled = original
        sampled.isSample = true
        #expect(!sampled.dialsTheSameWay(as: original))

        var verified = original
        verified.sslEnabled = true
        verified.sslConfiguration = SSLConfiguration(mode: .verifyFull)
        #expect(!verified.dialsTheSameWay(as: secured))
    }

    @Test("A tunnel that follows another SSH profile or route redials, and one with SSH off does not")
    func tunnelCredentialSourceChangesRedial() {
        var tunnelled = connection()
        tunnelled.sshEnabled = true
        tunnelled.sshConfiguration = SSHConfiguration(host: "bastion.example.com", port: 22, username: "deploy")

        var relinked = tunnelled
        relinked.sshProfileId = UUID()
        #expect(!relinked.dialsTheSameWay(as: tunnelled))

        var rerouted = tunnelled
        rerouted.sshRoute = PublishedSSHRoute(
            publisher: UUID(),
            input: SSHConfiguration(host: "bastion.example.com", port: 22, username: "deploy").publishedRouteInput,
            hops: [],
            target: .init(alias: "bastion", host: "10.0.0.5", port: 22, username: "deploy")
        )
        #expect(!rerouted.dialsTheSameWay(as: tunnelled))

        var direct = connection()
        let unlinked = direct
        direct.sshProfileId = UUID()
        #expect(direct.dialsTheSameWay(as: unlinked))
    }

    @Test("The Mac's Preferred falls back to plaintext where Required refuses, so switching between them redials")
    func macPreferredRedials() {
        var required = connection()
        required.sslEnabled = true
        required.sslConfiguration = SSLConfiguration(mode: .require)

        var preferred = required
        preferred.sslConfiguration = SSLConfiguration(mode: .require, isMacPreferred: true)

        #expect(!preferred.dialsTheSameWay(as: required))
    }
}

@Suite("Connection record changes")
struct ConnectionRecordChangeTests {
    private func connection(name: String = "Prod") -> DatabaseConnection {
        DatabaseConnection(name: name, type: .postgresql, host: "db.example.com", port: 5_432, username: "app")
    }

    @Test("A change that leaves the dialing alone is an edit")
    func presentationChangesAreEdits() {
        let original = connection()
        let edits: [(DatabaseConnection) -> DatabaseConnection] = [
            { var copy = $0; copy.name = "Production"; return copy },
            { var copy = $0; copy.color = .red; return copy },
            { var copy = $0; copy.sortOrder = 7; return copy },
            { var copy = $0; copy.groupId = UUID(); return copy },
            { var copy = $0; copy.tagIds = [UUID()]; return copy },
            { var copy = $0; copy.isFavorite = true; return copy },
            { var copy = $0; copy.safeModeLevel = .readOnly; return copy }
        ]

        for edit in edits {
            let updated = edit(original)
            #expect(ConnectionRecordChange.changes(from: [original], to: [updated]) == [.edited(updated)])
        }
    }

    @Test("A new host is a redial, a missing id a removal, and nothing else counts")
    func redialsRemovalsAndNoise() {
        let original = connection()
        var rehosted = original
        rehosted.host = "replica.example.com"
        let added = connection(name: "New")

        #expect(ConnectionRecordChange.changes(from: [original], to: [rehosted]) == [.redialed(rehosted)])
        #expect(ConnectionRecordChange.changes(from: [original], to: []) == [.removed(original.id)])
        #expect(ConnectionRecordChange.changes(from: [original], to: [original, added]).isEmpty)
    }

    @Test("Duplicate ids on either side do not trap")
    func duplicatesAreTolerated() {
        let original = connection()
        var renamed = original
        renamed.name = "Production"

        let changes = ConnectionRecordChange.changes(from: [original, original], to: [renamed, renamed])
        #expect(changes == [.edited(renamed)])
    }
}

@MainActor
@Suite("Connection coordinator store")
struct ConnectionCoordinatorStoreTests {
    private let fixture: AppStateFixture
    private let appState: AppState
    private let store: ConnectionCoordinatorStore

    init() throws {
        fixture = try AppStateFixture()
        appState = fixture.makeState(syncEnabled: false)
        store = ConnectionCoordinatorStore(connectionManager: appState.connectionManager)
    }

    private func connection(_ name: String) -> DatabaseConnection {
        DatabaseConnection(name: name, type: .postgresql, host: "\(name.lowercased()).example.com", port: 5_432)
    }

    @Test("A reorder reaches the open screen without rebuilding it")
    func reorderKeepsTheCoordinator() {
        let original = connection("A")
        let coordinator = store.coordinator(for: original, appState: appState)
        coordinator.selectedTable = TableInfo(name: "users")
        var reordered = original
        reordered.sortOrder = 5

        store.reconcile(from: [original], to: [reordered])

        let resolved = store.coordinator(for: reordered, appState: appState)
        #expect(resolved === coordinator)
        #expect(resolved.connection.sortOrder == 5)
        #expect(resolved.selectedTable?.name == "users")
        #expect(store.generation(for: original.id) == 0)
    }

    @Test("A tighter safe mode reaches the open screen in place")
    func safeModeReachesOpenScreen() {
        let original = connection("A")
        let coordinator = store.coordinator(for: original, appState: appState)
        var tightened = original
        tightened.safeModeLevel = .readOnly

        store.reconcile(from: [original], to: [tightened])

        #expect(store.coordinator(for: tightened, appState: appState) === coordinator)
        #expect(coordinator.connection.safeModeLevel == .readOnly)
    }

    @Test("A redial rebuilds only the connection that changed, once AppState asks for it")
    func redialRebuildsOnlyItsOwnScreen() async throws {
        let first = connection("A")
        let second = connection("B")
        #expect(appState.addConnection(first))
        #expect(appState.addConnection(second))
        let firstCoordinator = store.coordinator(for: first, appState: appState)
        let secondCoordinator = store.coordinator(for: second, appState: appState)
        let before = appState.connections
        let requests = appState.redialRequests

        #expect(appState.mutateConnection(first.id) { $0.host = "replica.example.com" } == .applied)
        store.reconcile(from: before, to: appState.connections)
        #expect(store.generation(for: first.id) == 0)
        #expect(firstCoordinator.connection.host == "replica.example.com")
        try await waitUntil { appState.redialRequests[first.id] == 1 }
        store.redial(from: requests, to: appState.redialRequests)
        let rehosted = try #require(appState.connections.first { $0.id == first.id })

        #expect(store.generation(for: first.id) == 1)
        #expect(store.coordinator(for: rehosted, appState: appState) !== firstCoordinator)
        #expect(store.generation(for: second.id) == 0)
        #expect(store.coordinator(for: second, appState: appState) === secondCoordinator)
    }

    @Test("A connection edited or deleted while an import holds its session drops the session once the import ends")
    func dropWaitsForTheImport() async throws {
        let factory = StubDriverFactory()
        let state = fixture.makeState(syncEnabled: false, driverFactory: factory)
        let store = ConnectionCoordinatorStore(connectionManager: state.connectionManager)
        let original = connection("A")
        let driver = MockDatabaseDriver()
        driver.scriptedTransactionState = .idle
        factory.queue(driver)
        let coordinator = store.coordinator(for: original, appState: state)
        await coordinator.connect()
        let gate = TestGate()
        let importRun = Task {
            try await state.sessionTransactions.track(original.id, importing: true) { await gate.enter() }
        }
        await gate.waitUntilEntered()

        store.reconcile(from: [original], to: [])
        try await Task.sleep(for: .milliseconds(50))
        #expect(state.connectionManager.session(for: original.id) != nil)

        await gate.open()
        try await importRun.value
        try await waitUntil { state.connectionManager.session(for: original.id) == nil }
    }

    @Test("A deleted connection keeps its screen up until the cover goes, and never reconnects")
    func deletionKeepsTheLastRecord() {
        let original = connection("A")
        let coordinator = store.coordinator(for: original, appState: appState)
        var renamed = original
        renamed.name = "Renamed"
        store.reconcile(from: [original], to: [renamed])

        store.reconcile(from: [renamed], to: [])

        #expect(store.generation(for: original.id) == 0)
        #expect(coordinator.session == nil)
        #expect(store.presentedRecord(for: original.id, in: [])?.name == "Renamed")
        #expect(store.presentedRecord(for: UUID(), in: []) == nil)

        store.discardRemovedRecords()
        #expect(store.presentedRecord(for: original.id, in: []) == nil)
    }

    @Test("A connection deleted before it was opened has nothing to present")
    func unopenedDeletionPresentsNothing() {
        let original = connection("A")

        store.reconcile(from: [original], to: [])

        #expect(store.presentedRecord(for: original.id, in: []) == nil)
    }

    @Test("Saving a rename over synced changes keeps them, and the open screen with it")
    func renameSaveKeepsSyncedChanges() async throws {
        let original = connection("A")
        #expect(appState.addConnection(original))
        let form = fixture.makeFormViewModel(editing: original)
        _ = store.coordinator(for: original, appState: appState)

        let beforeSync = appState.connections
        var synced = try #require(beforeSync.first)
        synced.safeModeLevel = .readOnly
        synced.isReadOnly = true
        synced.additionalFields["schema"] = "reporting"
        appState.applySyncedConnections([synced])
        store.reconcile(from: beforeSync, to: appState.connections)
        let generationAfterSync = store.generation(for: original.id)
        let coordinator = store.coordinator(for: synced, appState: appState)

        form.name = "Renamed"
        let beforeSave = appState.connections
        #expect(form.reconnectsAfterSave == false)
        let savedId = try #require(await form.save(appState: appState, secureStore: MockSecureStore()))
        store.reconcile(from: beforeSave, to: appState.connections)

        #expect(savedId == original.id)

        let stored = try #require(appState.connections.first)
        #expect(stored.name == "Renamed")
        #expect(stored.safeModeLevel == .readOnly)
        #expect(stored.additionalFields["schema"] == "reporting")
        #expect(store.generation(for: original.id) == generationAfterSync)
        #expect(store.coordinator(for: stored, appState: appState) === coordinator)
        #expect(coordinator.connection.name == "Renamed")
        #expect(coordinator.connection.safeModeLevel == .readOnly)
    }

    @Test("A password and host saved together while the form holds the scene rebuild the open screen once")
    func secretAndRedialSaveRebuildsOnce() async throws {
        let original = connection("A")
        #expect(appState.addConnection(original))
        let coordinator = store.coordinator(for: original, appState: appState)
        let form = fixture.makeFormViewModel(editing: original)
        store.holdRebuilds(true)

        form.password = "rotated"
        form.host = "replica.example.com"
        let reconnects = form.reconnectsAfterSave
        let beforeSave = appState.connections
        let requestsBefore = appState.redialRequests
        _ = try #require(await form.save(appState: appState, secureStore: MockSecureStore()))
        // A redial asked after the save lands after any the save asked for, as none of them has a session to end.
        let sentinel = UUID()
        appState.redialConnection(sentinel)
        try await waitUntil { appState.redialRequests[sentinel] == 1 }
        #expect(appState.redialRequests[original.id] == 1)
        store.redial(from: requestsBefore, to: appState.redialRequests)
        store.reconcile(from: beforeSave, to: appState.connections)

        #expect(reconnects)
        #expect(store.generation(for: original.id) == 0)
        #expect(coordinator.connection.host == "replica.example.com")

        store.holdRebuilds(false)

        #expect(store.generation(for: original.id) == 1)
        #expect(store.coordinator(for: original, appState: appState) !== coordinator)
    }

    @Test("A password saved in one window rebuilds the open screen in every window")
    func secretSaveRebuildsEveryWindow() async throws {
        let original = connection("A")
        #expect(appState.addConnection(original))
        let other = ConnectionCoordinatorStore(connectionManager: appState.connectionManager)
        let first = store.coordinator(for: original, appState: appState)
        let second = other.coordinator(for: original, appState: appState)
        let form = fixture.makeFormViewModel(editing: original)
        form.password = "rotated"
        let requestsBefore = appState.redialRequests

        _ = try #require(await form.save(appState: appState, secureStore: MockSecureStore()))
        try await waitUntil { appState.redialRequests[original.id] == 1 }
        for window in [store, other] {
            window.redial(from: requestsBefore, to: appState.redialRequests)
        }

        #expect(store.coordinator(for: original, appState: appState) !== first)
        #expect(other.coordinator(for: original, appState: appState) !== second)
    }

    @Test("A window holding its rebuild when a redial lands rebuilds later without ending the session")
    func heldRedialKeepsTheNewSession() {
        let original = connection("A")
        let coordinator = store.coordinator(for: original, appState: appState)
        store.holdRebuilds(true)

        store.redial(from: [:], to: [original.id: 1])
        #expect(store.coordinator(for: original, appState: appState) === coordinator)
        store.holdRebuilds(false)

        #expect(store.generation(for: original.id) == 1)
        #expect(store.coordinator(for: original, appState: appState) !== coordinator)
    }

    @Test("A path saved in its other spelling of é is a redial")
    func otherSpellingRedials() {
        let original = DatabaseConnection(name: "Cube", type: .duckdb, port: 0, database: "/data/caf\u{E9}.duckdb")
        var respelled = original
        respelled.database = "/data/cafe\u{301}.duckdb"
        var regranted = original
        regranted.additionalFields = ["duckdbFileAccessPath": "/data/cafe\u{301}.duckdb"]
        var granted = original
        granted.additionalFields = ["duckdbFileAccessPath": "/data/caf\u{E9}.duckdb"]

        #expect(ConnectionRecordChange.changes(from: [original], to: [respelled]) == [.redialed(respelled)])
        #expect(ConnectionRecordChange.changes(from: [granted], to: [regranted]) == [.redialed(regranted)])
    }

    @Test("A tunnel key or TLS file saved in its other spelling of é is a redial")
    func otherSpellingOfADialedFileRedials() {
        var tunnelled = DatabaseConnection(name: "Shop", type: .postgresql, host: "db.internal", port: 5432)
        tunnelled.sshEnabled = true
        tunnelled.sshConfiguration = SSHConfiguration(host: "bastion.example.com", port: 22, username: "deploy")
        tunnelled.sshConfiguration?.privateKeyPath = "/keys/caf\u{E9}"
        var rekeyed = tunnelled
        rekeyed.sshConfiguration?.privateKeyPath = "/keys/cafe\u{301}"

        var secured = DatabaseConnection(name: "Shop", type: .postgresql, host: "db.internal", port: 5432)
        secured.sslEnabled = true
        secured.sslConfiguration = SSLConfiguration(mode: .verifyFull)
        secured.sslConfiguration?.caCertificatePath = "/certs/caf\u{E9}.pem"
        var recertified = secured
        recertified.sslConfiguration?.caCertificatePath = "/certs/cafe\u{301}.pem"

        #expect(ConnectionRecordChange.changes(from: [tunnelled], to: [rekeyed]) == [.redialed(rekeyed)])
        #expect(ConnectionRecordChange.changes(from: [secured], to: [recertified]) == [.redialed(recertified)])
    }

    @Test("A redial that syncs in under unsaved edits updates the screen in place and rebuilds it once they go")
    func redialWaitsForUnsavedEdits() {
        let original = connection("A")
        let coordinator = store.coordinator(for: original, appState: appState)
        var rehosted = original
        rehosted.host = "replica.example.com"
        rehosted.safeModeLevel = .readOnly

        store.holdRebuilds(true)
        store.reconcile(from: [original], to: [rehosted])
        store.redial(from: [:], to: [original.id: 1])

        #expect(store.generation(for: original.id) == 0)
        #expect(store.coordinator(for: rehosted, appState: appState) === coordinator)
        #expect(coordinator.connection.safeModeLevel == .readOnly)

        store.holdRebuilds(false)

        #expect(store.generation(for: original.id) == 1)
        #expect(store.coordinator(for: rehosted, appState: appState) !== coordinator)
    }

    @Test("A reconnect asked for while an edit is unsaved runs once that edit goes")
    func reconnectWaitsForUnsavedEdits() {
        let original = connection("A")
        _ = store.coordinator(for: original, appState: appState)

        store.holdRebuilds(true)
        store.invalidate(original.id)
        #expect(store.generation(for: original.id) == 0)

        store.holdRebuilds(false)
        #expect(store.generation(for: original.id) == 1)
    }

    @Test("Several rebuilds held for one connection run once")
    func heldRebuildsCollapse() {
        let original = connection("A")
        _ = store.coordinator(for: original, appState: appState)
        var rehosted = original
        rehosted.host = "replica.example.com"
        var reported = rehosted
        reported.port = 5_433

        store.holdRebuilds(true)
        store.reconcile(from: [original], to: [rehosted])
        store.redial(from: [:], to: [original.id: 1])
        store.reconcile(from: [rehosted], to: [reported])
        store.redial(from: [original.id: 1], to: [original.id: 2])
        store.holdRebuilds(true)
        store.holdRebuilds(false)

        #expect(store.generation(for: original.id) == 1)
    }

    @Test("A record that dials another way ends its session once, so a window that follows late keeps the one another window opened since")
    func lateWindowKeepsTheNewSession() async throws {
        let factory = StubDriverFactory()
        let state = fixture.makeState(syncEnabled: false, driverFactory: factory)
        let first = ConnectionCoordinatorStore(connectionManager: state.connectionManager)
        let second = ConnectionCoordinatorStore(connectionManager: state.connectionManager)
        let original = connection("A")
        #expect(state.addConnection(original))
        let oldDriver = MockDatabaseDriver()
        let newDriver = MockDatabaseDriver()
        factory.queue(oldDriver)
        factory.queue(newDriver)
        await first.coordinator(for: original, appState: state).connect()
        _ = second.coordinator(for: original, appState: state)
        let before = state.connections
        let requests = state.redialRequests

        #expect(state.mutateConnection(original.id) { $0.host = "replica.example.com" } == .applied)
        try await waitUntil { state.redialRequests[original.id] == 1 }
        #expect(state.connectionManager.session(for: original.id) == nil)
        first.reconcile(from: before, to: state.connections)
        first.redial(from: requests, to: state.redialRequests)
        let rehosted = try #require(state.connections.first)
        await first.coordinator(for: rehosted, appState: state).connect()
        second.reconcile(from: before, to: state.connections)
        // The rebuild that keeps the session schedules no drop, so nothing is left to land after these checks.
        second.redial(from: requests, to: state.redialRequests)

        let session = try #require(state.connectionManager.session(for: original.id))
        #expect(session.driver as? MockDatabaseDriver === newDriver)
        #expect(factory.dialed.map(\.host) == ["a.example.com", "replica.example.com"])
        #expect(second.generation(for: original.id) == 1)
    }

    @Test("A record that dials another way under a row edit keeps every window on the old record and session until the edit goes")
    func redialWaitsForTheRowEdit() async throws {
        let factory = StubDriverFactory()
        let state = fixture.makeState(syncEnabled: false, driverFactory: factory)
        let first = ConnectionCoordinatorStore(connectionManager: state.connectionManager)
        let second = ConnectionCoordinatorStore(connectionManager: state.connectionManager)
        let original = connection("A")
        #expect(state.addConnection(original))
        factory.queue(MockDatabaseDriver())
        let editing = first.coordinator(for: original, appState: state)
        await editing.connect()
        let following = second.coordinator(for: original, appState: state)
        editing.isHeldByEditor = true
        let before = state.connections
        let requests = state.redialRequests

        #expect(state.mutateConnection(original.id) {
            $0.host = "replica.example.com"
            $0.safeModeLevel = .readOnly
        } == .applied)
        for window in [first, second] {
            window.reconcile(from: before, to: state.connections)
        }
        // A redial asked after the edit lands after any the edit let through.
        let sentinel = UUID()
        state.redialConnection(sentinel)
        try await waitUntil { state.redialRequests[sentinel] == 1 }

        #expect(state.redialRequests[original.id] == nil)
        #expect(state.connectionManager.session(for: original.id) != nil)
        #expect(editing.connection.host == "a.example.com")
        #expect(following.connection.host == "a.example.com")
        #expect(editing.connection.safeModeLevel == original.safeModeLevel)
        #expect(second.coordinator(for: original, appState: state) === following)
        #expect(second.presentedRecord(for: original.id, in: state.connections)?.host == "a.example.com")

        editing.isHeldByEditor = false
        try await waitUntil { state.redialRequests[original.id] == 1 }
        #expect(state.connectionManager.session(for: original.id) == nil)
        for window in [first, second] {
            window.redial(from: requests, to: state.redialRequests)
        }
        let rehosted = try #require(state.connections.first)

        #expect(first.coordinator(for: rehosted, appState: state).connection.host == "replica.example.com")
        #expect(second.coordinator(for: rehosted, appState: state).connection.host == "replica.example.com")
        #expect(second.generation(for: original.id) == 1)
        #expect(second.presentedRecord(for: original.id, in: state.connections)?.host == "replica.example.com")
    }

    @Test("A file replaced at the same path under a row edit ends the session once the edit goes")
    func sameRecordRedialWaitsForTheRowEdit() async throws {
        let factory = StubDriverFactory()
        let state = fixture.makeState(syncEnabled: false, driverFactory: factory)
        let store = ConnectionCoordinatorStore(connectionManager: state.connectionManager)
        let original = connection("A")
        #expect(state.addConnection(original))
        factory.queue(MockDatabaseDriver())
        let editing = store.coordinator(for: original, appState: state)
        await editing.connect()
        editing.isHeldByEditor = true

        state.redialConnection(original.id)
        state.redialConnection(original.id)
        let sentinel = UUID()
        state.redialConnection(sentinel)
        try await waitUntil { state.redialRequests[sentinel] == 1 }
        #expect(state.redialRequests[original.id] == nil)
        #expect(state.connectionManager.session(for: original.id) != nil)

        editing.isHeldByEditor = false
        try await waitUntil { state.redialRequests[original.id] == 1 }
        #expect(state.connectionManager.session(for: original.id) == nil)
    }

    @Test("A window closed under a row edit lets the redial it held run")
    func closedWindowReleasesTheHeldRedial() async throws {
        let original = connection("A")
        #expect(appState.addConnection(original))
        let editing = store.coordinator(for: original, appState: appState)
        editing.isHeldByEditor = true

        appState.redialConnection(original.id)
        #expect(appState.isHeldByEditor(original.id))
        store.retireAll()

        #expect(!appState.isHeldByEditor(original.id))
        try await waitUntil { appState.redialRequests[original.id] == 1 }
    }

    @Test("A connection deleted while a row edit holds its redial is not redialed")
    func deletionDropsTheHeldRedial() async throws {
        let original = connection("A")
        #expect(appState.addConnection(original))
        let editing = store.coordinator(for: original, appState: appState)
        editing.isHeldByEditor = true

        appState.redialConnection(original.id)
        appState.removeConnections([original.id])
        editing.isHeldByEditor = false
        let sentinel = UUID()
        appState.redialConnection(sentinel)
        try await waitUntil { appState.redialRequests[sentinel] == 1 }

        #expect(appState.redialRequests[original.id] == nil)
    }

    @Test("A connection deleted while its rebuild waits is not rebuilt")
    func deletionDropsHeldRebuild() {
        let original = connection("A")
        let coordinator = store.coordinator(for: original, appState: appState)
        var rehosted = original
        rehosted.host = "replica.example.com"

        store.holdRebuilds(true)
        store.reconcile(from: [original], to: [rehosted])
        store.redial(from: [:], to: [original.id: 1])
        store.reconcile(from: [rehosted], to: [])
        store.holdRebuilds(false)

        #expect(store.generation(for: original.id) == 0)
        #expect(coordinator.session == nil)
        #expect(store.presentedRecord(for: original.id, in: [])?.host == "replica.example.com")
    }
}
