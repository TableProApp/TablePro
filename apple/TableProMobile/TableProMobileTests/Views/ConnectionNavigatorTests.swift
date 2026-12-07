import Foundation
@testable import TableProMobile
import TableProModels
import Testing

struct ConnectionPlaceTests {
    @Test("A tab saved before the split view maps to the navigator that replaced it")
    func legacyTabsMapToNavigators() {
        #expect(ConnectionPlace(stored: "tables") == ConnectionPlace(navigator: .objects, opensQueryEditor: false))
        #expect(ConnectionPlace(stored: "info") == ConnectionPlace(navigator: .objects, opensQueryEditor: false))
        #expect(ConnectionPlace(stored: "query") == ConnectionPlace(navigator: .queries, opensQueryEditor: true))
        #expect(ConnectionPlace(stored: "history") == ConnectionPlace(navigator: .history, opensQueryEditor: false))
    }

    @Test("Every place reads back as it was stored")
    func placesRoundTrip() {
        for navigator in ConnectionNavigator.allCases {
            for opensQueryEditor in [false, true] {
                let place = ConnectionPlace(navigator: navigator, opensQueryEditor: opensQueryEditor)
                #expect(ConnectionPlace(stored: place.storedValue) == place)
            }
        }
    }

    @Test("Nothing stored, or a value no version wrote, restores nothing")
    func unknownValuesRestoreNothing() {
        #expect(ConnectionPlace(stored: nil) == nil)
        #expect(ConnectionPlace(stored: "") == nil)
        #expect(ConnectionPlace(stored: "search") == nil)
        #expect(ConnectionPlace(stored: "tables:queryEditor") == nil)
    }
}

@MainActor
struct ConnectionDetailTests {
    private let fixture: AppStateFixture
    private let appState: AppState
    private let store: ConnectionCoordinatorStore

    init() throws {
        fixture = try AppStateFixture()
        appState = fixture.makeState(syncEnabled: false)
        store = ConnectionCoordinatorStore(connectionManager: appState.connectionManager)
    }

    private func coordinator() -> ConnectionCoordinator {
        let connection = DatabaseConnection(name: "Shop", type: .postgresql, host: "shop.example.com", port: 5_432)
        return store.coordinator(for: connection, appState: appState)
    }

    private func clearStoredPlace(of coordinator: ConnectionCoordinator) {
        UserDefaults.standard.removeObject(forKey: ConnectionDefaultsKey.lastTab.name(for: coordinator.connection.id))
    }

    @Test("A picked table fills the detail, and clearing it leaves the query editor alone")
    func tableSelectionDrivesTheDetail() {
        let coordinator = coordinator()
        defer { clearStoredPlace(of: coordinator) }
        let users = TableInfo(name: "users")

        coordinator.selectedTable = users
        #expect(coordinator.detail == .table(users))

        coordinator.selectedTable = nil
        #expect(coordinator.detail == nil)

        coordinator.openQueryEditor()
        coordinator.selectedTable = nil
        #expect(coordinator.detail == .queryEditor)
        #expect(coordinator.selectedTable == nil)
    }

    @Test("Opening the editor with text hands it the text once")
    func openQueryEditorQueuesText() {
        let coordinator = coordinator()
        defer { clearStoredPlace(of: coordinator) }

        coordinator.openQueryEditor(with: "SELECT 1")
        #expect(coordinator.detail == .queryEditor)
        #expect(coordinator.pendingQuery == "SELECT 1")

        coordinator.pendingQuery = nil
        coordinator.openQueryEditor()
        #expect(coordinator.pendingQuery == nil)
    }

    @Test("The navigator and an open editor come back the next time the connection opens")
    func placeIsRestored() {
        let first = coordinator()
        defer { clearStoredPlace(of: first) }
        first.navigator = .history
        first.openQueryEditor()

        let reopened = ConnectionCoordinator(connection: first.connection, appState: appState)
        reopened.restorePersistedState()
        #expect(reopened.navigator == .history)
        #expect(reopened.detail == .queryEditor)
    }

    @Test("A connection last left on the Query tab reopens on Queries with the editor")
    func legacyQueryTabRestoresTheEditor() {
        let coordinator = coordinator()
        defer { clearStoredPlace(of: coordinator) }
        UserDefaults.standard.set("query", forKey: ConnectionDefaultsKey.lastTab.name(for: coordinator.connection.id))

        coordinator.restorePersistedState()
        #expect(coordinator.navigator == .queries)
        #expect(coordinator.detail == .queryEditor)
    }
}
