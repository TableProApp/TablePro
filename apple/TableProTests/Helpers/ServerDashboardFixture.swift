import Combine
import Foundation
@testable import TablePro
import TableProTestSupport

// One saved query tile on a connected MySQL session. The layout is stored before the dashboard opens, so nothing runs
// until the test asks.
@MainActor
struct ServerDashboardFixture {
    static let saved = SQLFavorite(name: "Queued jobs", query: "SELECT count(*) FROM jobs")

    let connection: DatabaseConnection
    let driver: MockDatabaseDriver
    let viewModel: ServerDashboardViewModel
    let suite: EphemeralDefaults

    init(checked schema: String = "app", interval: DashboardTileInterval = .dashboard) throws {
        connection = TestFixtures.makeConnection(database: "app", type: .mysql)
        driver = MockDatabaseDriver(connection: connection)
        driver.currentSchema = schema
        var session = ConnectionSession(connection: connection, driver: driver)
        session.status = .connected
        session.browseDatabase = "app"
        // Match the driver's schema so the dashboard's metadata reads lend this idle session rather than
        // wait on a pooled connection no mock can open.
        session.browseSchema = schema
        DatabaseManager.shared.injectSession(session, for: connection.id)

        suite = try EphemeralDefaults()
        let defaults = suite.defaults
        let storage = ServerDashboardTileStorage(defaults: { defaults })
        storage.save(
            ServerDashboardTileLayout(tiles: [DashboardTile(favoriteId: Self.saved.id, interval: interval)]),
            for: connection.id
        )
        let checked = DatabaseScope(connectionId: connection.id, database: "app", schema: schema)
        viewModel = ServerDashboardViewModel(
            connectionId: connection.id,
            databaseType: .mysql,
            services: .live,
            tileEnvironment: DashboardTileBoard.Environment(
                loadCatalog: { _ in DashboardSavedQueryCatalog(favorites: [Self.saved], folders: []) },
                savedQueriesDidChange: Empty<UUID?, Never>().eraseToAnyPublisher(),
                gate: AlwaysAllowGate(),
                forcesWrite: { _ in false },
                safeModeLevel: { _ in .silent },
                chartsAvailable: { false },
                nullDisplay: { "NULL" },
                storage: storage,
                runsIn: { _ in checked }
            )
        )
    }

    var tileRuns: Int {
        driver.executedQueries.filter { $0 == Self.saved.query }.count
    }

    func tearDown() {
        viewModel.stopAutoRefresh()
        DatabaseManager.shared.removeSession(for: connection.id)
    }
}
