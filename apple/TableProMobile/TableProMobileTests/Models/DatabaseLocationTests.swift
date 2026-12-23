import Foundation
@testable import TableProMobile
import TableProModels
import Testing

struct DatabaseLocationTests {
    private func location(database: String? = nil, schema: String? = nil) -> DatabaseLocation {
        DatabaseLocation(connectionName: "Shop", database: database, schema: schema)
    }

    @Test("An engine with schemas names both, one without names the database")
    func namesDatabaseAndSchema() {
        let both = String(format: String(localized: "%1$@, %2$@"), "app", "sales")
        #expect(location(database: "app", schema: "sales").underConnection == both)
        #expect(location(database: "app", schema: "sales").underObject == both)
        #expect(location(database: "app").underConnection == "app")
        #expect(location(database: "app").underObject == "app")
    }

    @Test("With no database to name, the connection stands in, except under its own name")
    func connectionStandsIn() {
        #expect(location(database: "").underObject == "Shop")
        #expect(location(database: "").underConnection == nil)
        #expect(location(schema: "main").underObject == String(format: String(localized: "%1$@, %2$@"), "Shop", "main"))
        #expect(location(schema: "main").underConnection == "main")
    }

    @Test("A window is named by its connection and database")
    func windowTitle() {
        #expect(location(database: "app", schema: "sales").windowTitle == String(format: String(localized: "%1$@: %2$@"), "Shop", "app"))
        #expect(location().windowTitle == "Shop")
    }

    @Test("A confirmation says which database and schema the table is in")
    func confirmation() {
        let message = "Gone for good."
        let full = location(database: "app", schema: "sales").confirming(message)
        #expect(full.hasPrefix(message))
        #expect(full.contains("app") && full.contains("sales"))
        #expect(location(database: "app").confirming(message).contains("app"))
        #expect(location(schema: "sales").confirming(message).contains("sales"))
        #expect(location().confirming(message) == message)
    }
}

@MainActor
struct ConnectionLocationTests {
    private let fixture: AppStateFixture
    private let appState: AppState

    init() throws {
        fixture = try AppStateFixture()
        appState = fixture.makeState(syncEnabled: false, driverFactory: StubDriverFactory())
    }

    private func location(_ type: DatabaseType, database: String?, schema: String?) -> DatabaseLocation {
        let connection = DatabaseConnection(name: "Shop", type: type, host: "db.example.com", port: 1, database: "")
        return ConnectionCoordinator(connection: connection, appState: appState).location(database: database, schema: schema)
    }

    @Test("PostgreSQL, SQL Server and DuckDB name the schema", arguments: [DatabaseType.postgresql, .mssql, .duckdb])
    func enginesWithSchemas(type: DatabaseType) {
        let found = location(type, database: "app", schema: "sales")
        #expect(found.database == "app")
        #expect(found.schema == "sales")
    }

    @Test("MySQL's qualifier is the database, so a referenced table names the one it is in")
    func mySQLQualifier() {
        let found = location(.mysql, database: "app", schema: "crm")
        #expect(found.database == "crm")
        #expect(found.schema == nil)
    }

    @Test("Engines without schemas never name one", arguments: [DatabaseType.clickhouse, .mongodb, .redis, .sqlite])
    func enginesWithoutSchemas(type: DatabaseType) {
        let found = location(type, database: "app", schema: "public")
        #expect(found.database == "app")
        #expect(found.schema == nil)
    }
}
