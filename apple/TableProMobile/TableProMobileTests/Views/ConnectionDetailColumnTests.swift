import SwiftUI
import TableProDatabase
@testable import TableProMobile
import TableProModels
import Testing
import UIKit

// The split view is the system's, so what the column does when it is taken off screen and put back is the real thing.
@MainActor
struct ConnectionDetailColumnTests {
    private let fixture: AppStateFixture
    private let driver = MockDatabaseDriver()
    private let objects: SceneObjects
    private let menuState = SceneMenuState()
    private let connection = DatabaseConnection(
        name: "Shop", type: .mysql, host: "shop.example.com", port: 3_306, database: "shop"
    )

    init() throws {
        fixture = try AppStateFixture()
        let factory = StubDriverFactory()
        driver.scriptedTables = [TableInfo(name: "orders"), TableInfo(name: "users"), TableInfo(name: "notes")]
        driver.scriptedColumns = [ColumnInfo(name: "id", typeName: "INTEGER", isPrimaryKey: true, ordinalPosition: 0)]
        driver.scriptedTransactionState = .idle
        factory.queue(driver)
        let appState = fixture.makeState(syncEnabled: false, driverFactory: factory)
        objects = SceneObjects(
            appState: appState,
            coordinatorStore: ConnectionCoordinatorStore(connectionManager: appState.connectionManager),
            presenter: ScenePresenter(),
            menuState: menuState
        )
    }

    @Test("On a phone, every table opened after going back loads and stays on screen", .timeLimit(.minutes(1)))
    func tablesOpenedAfterGoingBackLoad() async throws {
        let coordinator = objects.coordinatorStore.coordinator(for: connection, appState: objects.appState)
        // The coordinator remembers the place it was left in, so the test takes that record away again.
        let defaults: UserDefaults = .standard
        defer { defaults.removeObject(forKey: ConnectionDefaultsKey.lastTab.name(for: connection.id)) }
        await coordinator.connect()
        objects.presenter.showConnection()
        let window = try hostedOnPhone(CollapsedSplit(connection: connection, objects: objects))
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }

        for name in ["orders", "users", "notes", "orders"] {
            coordinator.selectedTable = TableInfo(name: name)
            objects.presenter.showDetail()
            #expect(await loadsAndRests(), "\(name) never came to rest")

            objects.presenter.compactColumn = .content
            #expect(await holds { menuState.table == nil }, "\(name) is still on screen after going back")
            coordinator.selectedTable = nil
        }
    }

    // The menu bar has a table only while the browser is on screen, and Add Row only once its columns were read.
    private func loadsAndRests() async -> Bool {
        var reads = -1
        var restingTurns = 0
        return await holds {
            let isLoaded = menuState.table?.canAddRow == true
            restingTurns = isLoaded && driver.executedQueries.count == reads ? restingTurns + 1 : 0
            reads = driver.executedQueries.count
            return restingTurns == 10
        }
    }

    private func holds(_ condition: () -> Bool) async -> Bool {
        for _ in 0 ..< 100 {
            if condition() { return true }
            try? await Task.sleep(for: .milliseconds(50))
        }
        return condition()
    }

    private func hostedOnPhone(_ root: some View) throws -> UIWindow {
        let scene = try #require(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 402, height: 678)
        let host = UIHostingController(rootView: root)
        host.traitOverrides.horizontalSizeClass = .compact
        window.rootViewController = host
        window.makeKeyAndVisible()
        window.layoutIfNeeded()
        return window
    }
}

private struct CollapsedSplit: View {
    let connection: DatabaseConnection
    let objects: SceneObjects

    var body: some View {
        @Bindable var presenter = objects.presenter
        NavigationSplitView(preferredCompactColumn: $presenter.compactColumn) {
            Text(verbatim: "Connections")
        } content: {
            Text(verbatim: "Objects")
        } detail: {
            ConnectionDetailColumn(connection: connection)
        }
        .sceneObjects(objects)
    }
}
