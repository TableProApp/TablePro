import SwiftUI
@testable import TableProMobile
import TableProModels
import Testing
import UIKit

// Each root is hosted with no ancestor, as macOS builds a presented root; an object it misses traps the host.
@MainActor
struct SceneObjectsTests {
    private let fixture: AppStateFixture
    private let objects: SceneObjects

    init() throws {
        fixture = try AppStateFixture()
        let appState = fixture.makeState(syncEnabled: false)
        objects = SceneObjects(
            appState: appState,
            coordinatorStore: ConnectionCoordinatorStore(connectionManager: appState.connectionManager),
            presenter: ScenePresenter(),
            menuState: SceneMenuState()
        )
    }

    @Test("The connection info sheet renders with no environment from its presenter")
    func infoSheetRendersOnItsOwn() throws {
        let absent = DatabaseConnection(name: "Absent", type: .sqlite, host: "", port: 0, database: "absent.sqlite")
        let coordinator = objects.coordinatorStore.coordinator(for: absent, appState: objects.appState)
        try expectRenders(ConnectionInfoSheet(coordinator: coordinator, objects: objects))
    }

    @Test("The connection form sheet renders with no environment from its presenter")
    func formSheetRendersOnItsOwn() throws {
        try expectRenders(ConnectionFormSheet(connection: nil, objects: objects) { _ in })
    }

    @Test("A row renders with no coordinator from the stack that pushed it", arguments: [TableInfo(name: "users"), nil])
    func rowRendersOnItsOwn(table: TableInfo?) throws {
        let absent = DatabaseConnection(name: "Absent", type: .sqlite, host: "", port: 0, database: "absent.sqlite")
        let coordinator = objects.coordinatorStore.coordinator(for: absent, appState: objects.appState)
        let row = RowDetailViewModel(
            columns: [ColumnInfo(name: "id", typeName: "INTEGER", ordinalPosition: 0)],
            rows: [Row(cells: [.text("1")])],
            initialIndex: 0,
            table: table
        )
        let pushed = PushedRowDetail(viewModel: row, coordinator: coordinator)
        try expectRenders(NavigationStack { pushed }.sceneObjects(objects))
    }

    private func expectRenders(_ root: some View) throws {
        let scene = try #require(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }
        let host = UIHostingController(rootView: root)
        window.rootViewController = host
        window.makeKeyAndVisible()
        window.layoutIfNeeded()

        #expect(host.view.window === window)
    }
}
