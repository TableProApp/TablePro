import Foundation
@testable import TablePro
import TableProSQLGrammar
import TableProTestSupport
import Testing

// A tablepro://connect/<id>/table/<name> link opens its tab before the catalog says what the name is.
@MainActor
struct TableTabCatalogKindTests {
    private let connection = TestFixtures.makeConnection(database: "db", type: .duckdb)

    private var scope: DatabaseScope {
        DatabaseScope(connectionId: connection.id, database: "db", schema: nil)
    }

    private static let tables = [
        TestFixtures.makeTableInfo(name: "orders"),
        TestFixtures.makeTableInfo(name: "daily_totals", type: .materializedView),
    ]

    private func load(_ schemaService: SchemaService) async {
        let catalogDriver = MockDatabaseDriver(connection: connection)
        catalogDriver.tablesToReturn = Self.tables
        await schemaService.load(connectionId: connection.id, driver: catalogDriver, connection: connection, scope: scope)
    }

    private func fixture(reading schemaService: SchemaService) -> CoordinatorFixture {
        CoordinatorFixture(
            connection: connection, driver: MockDatabaseDriver(connection: connection),
            services: AppServices.live.reading(catalogFrom: schemaService)
        )
    }

    // What `EditorTabOpener` builds from a link's payload: a name, no kind.
    private func linkedTab(_ name: String) -> QueryTab {
        QueryTab(title: name, query: "SELECT * FROM \(name)", tabType: .table, tableName: name)
    }

    private func tab(_ id: UUID, in fixture: CoordinatorFixture) -> QueryTab? {
        fixture.tabManager.tabs.first { $0.id == id }
    }

    @Test("A linked materialized view opened while the catalog is loaded reads as one, as from the sidebar")
    func linkIntoLoadedCatalog() async throws {
        let schemaService = SchemaService()
        await load(schemaService)
        let fixture = fixture(reading: schemaService)
        let tabId = fixture.addTab(linkedTab("daily_totals")).id

        #expect(fixture.coordinator.adoptCatalogKind(tabId: tabId))

        let adopted = try #require(tab(tabId, in: fixture))
        #expect(adopted.tableContext.objectType == .materializedView)
        #expect(adopted.tableContext.isView)
        #expect(!adopted.tableContext.allowsRowEditing)
        #expect(EditorTabSymbol.name(for: adopted) == "eye")
    }

    @Test("A linked materialized view opened before its connection's catalog lands takes the kind when it lands")
    func linkBeforeCatalogLoads() async throws {
        let schemaService = SchemaService()
        let fixture = fixture(reading: schemaService)
        let tabId = fixture.addTab(linkedTab("daily_totals")).id
        #expect(!fixture.coordinator.adoptCatalogKind(tabId: tabId))
        #expect(tab(tabId, in: fixture)?.tableContext.objectType == nil)

        await load(schemaService)

        try await waitUntil { tab(tabId, in: fixture)?.tableContext.objectType == .materializedView }
        #expect(tab(tabId, in: fixture)?.tableContext.isView == true)
    }

    @Test("A tab that already has its kind, or a name the catalog does not list, is left as it is")
    func knownKindsAndUnlistedNamesStay() async throws {
        let schemaService = SchemaService()
        await load(schemaService)
        let fixture = fixture(reading: schemaService)
        var sidebarOpened = linkedTab("daily_totals")
        sidebarOpened.tableContext.objectType = .table
        let keptId = fixture.addTab(sidebarOpened, select: false).id
        let unlistedId = fixture.addTab(linkedTab("typed_in_link")).id

        fixture.coordinator.adoptCatalogKinds()

        #expect(tab(keptId, in: fixture)?.tableContext.objectType == .table)
        #expect(tab(unlistedId, in: fixture)?.tableContext.objectType == nil)
        #expect(tab(unlistedId, in: fixture)?.tableContext.isView == false)
    }

    @Test("A Structure view built as a table's before the kind landed is built again, unless it holds staged edits")
    func structureSessionFollowsTheKind() async throws {
        let schemaService = SchemaService()
        await load(schemaService)
        let fixture = fixture(reading: schemaService)
        let idleId = fixture.addTab(linkedTab("daily_totals")).id
        let stagedId = fixture.addTab(linkedTab("daily_totals"), select: false).id
        let coordinator = fixture.coordinator
        coordinator.structureSessions[idleId] = TestFixtures.makeStructureSession(
            connection: connection, database: "db", table: "daily_totals"
        )
        let staged = TestFixtures.makeStructureSession(connection: connection, database: "db", table: "daily_totals")
        staged.changeManager.addNewColumn()
        coordinator.structureSessions[stagedId] = staged

        coordinator.adoptCatalogKinds()

        #expect(coordinator.structureSessions[idleId] == nil)
        #expect(coordinator.structureSessions[stagedId] === staged)

        staged.changeManager.discardChanges()

        try await waitUntil { coordinator.structureSessions[stagedId] == nil }
    }

    @Test("A catalog change that finishes after the catalog reloaded hands the kind over then")
    func catalogChangeRetriesTheKind() async throws {
        let schemaService = SchemaService()
        await load(schemaService)
        let fixture = fixture(reading: schemaService)
        let tabId = fixture.addTab(linkedTab("daily_totals")).id

        fixture.coordinator.applyCatalogChange(CatalogChange(connectionId: connection.id, kinds: .everything))

        #expect(tab(tabId, in: fixture)?.tableContext.objectType == .materializedView)
    }

    @Test("The rows already on screen take the kind too, so a cell edit is refused on them")
    func activeResultOriginFollows() async throws {
        let schemaService = SchemaService()
        await load(schemaService)
        let fixture = fixture(reading: schemaService)
        let result = ResultSet(label: "daily_totals", tableRows: TableRows())
        result.origin = ResultOrigin(tableName: "daily_totals", isEditable: true)
        var linked = linkedTab("daily_totals")
        linked.display.resultSets = [result]
        linked.display.activeResultSetId = result.id
        let tabId = fixture.addTab(linked).id

        #expect(fixture.coordinator.adoptCatalogKind(tabId: tabId))

        let origin = try #require(tab(tabId, in: fixture)?.display.activeResultSet?.origin)
        #expect(origin.objectType == .materializedView)
        #expect(origin.isView)
    }
}
