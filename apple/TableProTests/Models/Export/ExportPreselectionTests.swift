//
//  ExportPreselectionTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct ExportPreselectionTests {
    @Test("Named tables only select inside the current container")
    func namedTablesStayInCurrentContainer() {
        let preselection = ExportPreselection.tables(names: ["users"], scope: nil)

        #expect(preselection.selects(object: "users", kind: .table, inContainer: .database("sales"), isCurrentContainer: true))
        #expect(!preselection.selects(object: "users", kind: .table, inContainer: .database("analytics"), isCurrentContainer: false))
    }

    /// The reported bug: `orders` in both `public` and `reporting`, exporting the `reporting` one.
    /// Before this, the dialog matched the bare name against whichever schema it called current.
    @Test("A schema-scoped table preselection selects only its own schema")
    func schemaScopedTablesStayInTheirSchema() {
        let preselection = ExportPreselection.tables(names: ["orders"], scope: .schema(database: "app", schema: "reporting"))

        #expect(preselection.selects(
            object: "orders", kind: .table,
            inContainer: .schema(database: "app", schema: "reporting"), isCurrentContainer: false
        ))
        #expect(!preselection.selects(
            object: "orders", kind: .table,
            inContainer: .schema(database: "app", schema: "public"), isCurrentContainer: true
        ))
    }

    /// `isCurrentContainer` is computed from the engine's static default schema name, which is ""
    /// on the five engines that hang tables off schemas, so it answers false everywhere on those.
    /// A named schema is what makes the preselection reachable there at all.
    @Test("A named schema selects even where nothing is the current container")
    func namedSchemaWorksWithoutACurrentContainer() {
        let preselection = ExportPreselection.tables(names: ["orders"], scope: .schema(database: "app", schema: "SALES"))

        #expect(preselection.selects(
            object: "orders", kind: .table,
            inContainer: .schema(database: "app", schema: "SALES"), isCurrentContainer: false
        ))
    }

    @Test("A table preselection with no schema keeps the old current-container rule")
    func unscopedTablesFallBackToCurrentContainer() {
        let preselection = ExportPreselection.tables(names: ["users"], scope: nil)

        #expect(preselection.selects(
            object: "users", kind: .table,
            inContainer: .schema(database: "app", schema: "public"), isCurrentContainer: true
        ))
    }

    @Test("Each row of a sidebar selection keeps its own schema")
    func sidebarSelectionKeepsEachScope() {
        let preselection = ExportPreselection.tables(fromSidebarSelection: [
            Self.ref("orders", schema: "sales"),
            Self.ref("orders", schema: "audit"),
            Self.ref("users", schema: "audit"),
        ], grouping: .bySchema)
        func selects(_ name: String, in schema: String, isCurrent: Bool = false) -> Bool {
            preselection.selects(
                object: name, kind: .table,
                inContainer: .schema(database: "app", schema: schema), isCurrentContainer: isCurrent
            )
        }

        #expect(selects("orders", in: "sales"))
        #expect(selects("orders", in: "audit"))
        #expect(selects("users", in: "audit"))
        #expect(!selects("users", in: "sales"))
        #expect(!selects("orders", in: "public", isCurrent: true))
        #expect(preselection.singleTableName == nil)
    }

    /// Cassandra reports its keyspace as a schema and Teradata writes the database into one, yet
    /// both group by database, so the dialog lists no schema rows at all. Scoping those to a schema
    /// matched nothing and lost the preselection entirely.
    @Test("An engine that groups by database is scoped to the database, schema or not")
    func byDatabaseEnginesScopeToTheDatabase() {
        let ref = Self.ref("orders", schema: "keyspace_one")
        let scope = ExportPreselection.scope(for: ref, grouping: .byDatabase)

        #expect(scope == .database("app"))

        let preselection = ExportPreselection.tables(names: ["orders"], scope: scope)
        #expect(preselection.selects(
            object: "orders", kind: .table,
            inContainer: .database("app"), isCurrentContainer: false
        ))
        #expect(!preselection.selects(
            object: "orders", kind: .table,
            inContainer: .database("other"), isCurrentContainer: true
        ))
    }

    @Test("A schema-grouped engine is scoped to the schema")
    func schemaGroupedEnginesScopeToTheSchema() {
        let ref = Self.ref("orders", schema: "reporting")
        #expect(ExportPreselection.scope(for: ref, grouping: .bySchema)
            == .schema(database: "app", schema: "reporting"))
        #expect(ExportPreselection.scope(for: ref, grouping: .hierarchicalSchema)
            == .schema(database: "app", schema: "reporting"))
    }

    /// The section holding the preselected table opens, or a correctly ticked row sits inside a
    /// collapsed section and reads as nothing selected.
    @Test("A row that names no schema is ticked in the current schema only")
    func unqualifiedRowStaysInTheCurrentSchema() {
        let preselection = ExportPreselection.tables(fromSidebarSelection: [
            Self.ref("orders", schema: nil),
            Self.ref("users", schema: "audit"),
        ], grouping: .bySchema)
        func selectsOrders(in schema: String, isCurrent: Bool) -> Bool {
            preselection.selects(
                object: "orders", kind: .table,
                inContainer: .schema(database: "app", schema: schema), isCurrentContainer: isCurrent
            )
        }

        #expect(selectsOrders(in: "public", isCurrent: true))
        #expect(!selectsOrders(in: "audit", isCurrent: false))
    }

    @Test("A row that names no schema belongs to the browsed one, whatever the default is")
    func unqualifiedRowBelongsToTheBrowsedSchema() {
        let preselection = ExportPreselection.tables(
            fromSidebarSelection: [Self.ref("orders", schema: nil)], grouping: .bySchema, browsedSchema: "sales"
        )

        #expect(preselection.tableScopes == [.schema(database: "app", schema: "sales")])
        #expect(!preselection.selects(
            object: "orders", kind: .table,
            inContainer: .schema(database: "app", schema: "public"), isCurrentContainer: true
        ))
    }

    @Test("A connection with no database matches its schema whether that reads as nil or empty")
    func absentDatabaseMatches() {
        let preselection = ExportPreselection.tables(
            names: ["orders"], scope: .schema(database: nil, schema: "reporting")
        )

        #expect(preselection.selects(
            object: "orders", kind: .table,
            inContainer: .schema(database: "", schema: "reporting"), isCurrentContainer: false
        ))
    }

    @Test("Only a table preselection has table scopes")
    func containerPreselectionHasNoTableScope() {
        #expect(ExportPreselection.containers([.database("sales")]).tableScopes.isEmpty)
        #expect(ExportPreselection.tables(names: ["orders"], scope: .database("app")).tableScopes == [.database("app")])
    }

    private static func ref(_ name: String, schema: String?) -> DatabaseTreeTableRef {
        DatabaseTreeTableRef(
            database: "app",
            schema: schema,
            table: TableInfo(name: name, type: .table, rowCount: nil, schema: schema)
        )
    }

    @Test("A container preselection selects every table it holds")
    func containerSelectsAllItsTables() {
        let preselection = ExportPreselection.containers([.database("analytics")])

        #expect(preselection.selects(object: "events", kind: .table, inContainer: .database("analytics"), isCurrentContainer: false))
        #expect(preselection.selects(object: "sessions", kind: .table, inContainer: .database("analytics"), isCurrentContainer: false))
    }

    @Test("A container preselection ignores tables in other containers")
    func containerIgnoresOtherContainers() {
        let preselection = ExportPreselection.containers([.database("analytics")])

        #expect(!preselection.selects(object: "events", kind: .table, inContainer: .database("sales"), isCurrentContainer: true))
    }

    @Test("Schema containers match by schema name")
    func schemaContainersMatchByName() {
        let preselection = ExportPreselection.containers([.schema(database: "sales", schema: "reporting")])

        #expect(preselection.selects(object: "totals", kind: .table, inContainer: .schema(database: "sales", schema: "reporting"), isCurrentContainer: false))
        #expect(!preselection.selects(object: "totals", kind: .table, inContainer: .schema(database: "sales", schema: "public"), isCurrentContainer: true))
    }

    @Test("A single table names the export file")
    func singleTableNamesTheFile() {
        #expect(ExportPreselection.tables(names: ["users"], scope: nil).singleTableName == "users")
        #expect(ExportPreselection.tables(names: ["users", "orders"], scope: nil).singleTableName == nil)
        #expect(ExportPreselection.containers([.database("sales")]).singleTableName == nil)
    }

    @MainActor
    @Test("A file database names the export file by its file name, a server database by its name")
    func defaultFileNameOfTheDatabase() {
        let none = ExportPreselection.tables(names: [], scope: nil)
        let two = ExportPreselection.tables(names: ["users", "orders"], scope: nil)

        #expect(none.defaultFileName(database: "/path/to/shop.sqlite", type: .sqlite) == "shop")
        #expect(two.defaultFileName(database: "/path/to/shop.sqlite", type: .sqlite) == "shop")
        #expect(none.defaultFileName(database: "/path/to/ledger.beancount", type: .beancount) == "ledger")
        #expect(none.defaultFileName(database: "sales", type: .postgresql) == "sales")
        #expect(none.defaultFileName(database: "app.v2", type: .mysql) == "app.v2")
        #expect(none.defaultFileName(database: "", type: .sqlite) == nil)
    }

    @MainActor
    @Test("One table or one container names the export file before the database does")
    func defaultFileNameOfASelection() {
        let table = ExportPreselection.tables(names: ["users"], scope: nil)
        let container = ExportPreselection.containers([.database("sales")])

        #expect(table.defaultFileName(database: "/path/to/shop.sqlite", type: .sqlite) == "users")
        #expect(container.defaultFileName(database: "app", type: .postgresql) == "sales")
    }

    /// The dialog opens its own connection to whichever database the containers name, so a
    /// container outside the active database is preselectable wherever that is possible.
    @Test("Containers in any reachable database can be preselected")
    func canPreselectRules() {
        #expect(ExportPreselection.canPreselect(
            containers: [.database("analytics")], activeDatabase: "sales", canReachOtherDatabases: true
        ))
        #expect(ExportPreselection.canPreselect(
            containers: [.schema(database: "sales", schema: "reporting")],
            activeDatabase: "sales", canReachOtherDatabases: true
        ))
        #expect(ExportPreselection.canPreselect(
            containers: [.schema(database: "analytics", schema: "reporting")],
            activeDatabase: "sales", canReachOtherDatabases: true
        ))
        #expect(!ExportPreselection.canPreselect(
            containers: [], activeDatabase: "sales", canReachOtherDatabases: true
        ))
    }

    /// DuckDB and PGlite hold their database inside the driver instance, so a second connection
    /// reaches a different database. The dialog cannot scope to one, so Export is withheld.
    @Test("An engine that cannot reach another database only preselects the active one")
    func canPreselectWithoutReachingOtherDatabases() {
        #expect(ExportPreselection.canPreselect(
            containers: [.database("main")], activeDatabase: "main", canReachOtherDatabases: false
        ))
        #expect(!ExportPreselection.canPreselect(
            containers: [.database("analytics")], activeDatabase: "main", canReachOtherDatabases: false
        ))
    }

    @Test("Containers spread over several databases are not preselectable")
    func mixedDatabasesAreNotPreselectable() {
        #expect(!ExportPreselection.canPreselect(
            containers: [.database("sales"), .database("analytics")],
            activeDatabase: "sales", canReachOtherDatabases: true
        ))
    }

    // MARK: - Container kinds

    /// The reported defect: a preselected database was matched against schema names, so on a
    /// schema-grouped engine it selected nothing at all.
    @Test("A preselected database selects every schema inside it")
    func databaseSelectsItsSchemas() {
        let preselection = ExportPreselection.containers([.database("app")])

        #expect(preselection.selects(object: "users", kind: .table, inContainer: .schema(database: "app", schema: "public"),
            isCurrentContainer: true
        ))
        #expect(preselection.selects(object: "totals", kind: .table, inContainer: .schema(database: "app", schema: "reporting"),
            isCurrentContainer: false
        ))
    }

    @Test("A preselected database never reaches into another database's schemas")
    func databaseDoesNotSelectAnotherDatabasesSchemas() {
        let preselection = ExportPreselection.containers([.database("analytics")])

        #expect(!preselection.selects(object: "users", kind: .table, inContainer: .schema(database: "app", schema: "public"),
            isCurrentContainer: true
        ))
    }

    /// Names crossed dimensions before: a schema called `analytics` matched a preselected database
    /// called `analytics`, in a different database entirely.
    @Test("A schema does not match a database of the same name")
    func schemaDoesNotMatchASameNamedDatabase() {
        let preselection = ExportPreselection.containers([.schema(database: "app", schema: "analytics")])

        #expect(!preselection.selects(object: "events", kind: .table, inContainer: .database("analytics"), isCurrentContainer: false
        ))
        #expect(!preselection.selects(object: "events", kind: .table, inContainer: .schema(database: "other", schema: "analytics"),
            isCurrentContainer: false
        ))
    }

    // MARK: - Scoped database

    @Test("A preselection names the one database the dialog should scope to")
    func scopedDatabaseNamesASingleDatabase() {
        #expect(ExportPreselection.containers([.database("analytics")]).scopedDatabase == "analytics")
        #expect(ExportPreselection.containers([
            .schema(database: "app", schema: "public"),
            .schema(database: "app", schema: "reporting"),
        ]).scopedDatabase == "app")
        #expect(ExportPreselection.containers([
            .database("app"), .database("analytics"),
        ]).scopedDatabase == nil)
        #expect(ExportPreselection.tables(names: ["users"], scope: nil).scopedDatabase == nil)
    }

    @Test("Container names are exposed for expansion and file naming")
    func containerNamesExposed() {
        let preselection = ExportPreselection.containers([.database("sales"), .database("analytics")])

        #expect(preselection.containerNames == ["sales", "analytics"])
        #expect(ExportPreselection.tables(names: ["users"], scope: nil).containerNames.isEmpty)
    }

    // MARK: - Spellings

    @Test("A table preselection selects only the spelling it names")
    func tablePreselectionKeepsItsSpelling() {
        let container = DatabaseContainerRef.schema(database: "app", schema: "public")
        let preselection = ExportPreselection.tables(names: ["caf\u{E9}"], scope: container)

        #expect(preselection.selects(object: "caf\u{E9}", kind: .table, inContainer: container, isCurrentContainer: false))
        #expect(!preselection.selects(object: "cafe\u{301}", kind: .table, inContainer: container, isCurrentContainer: false))
    }

    @Test("A sidebar selection of both spellings keeps both tables")
    func sidebarSelectionKeepsBothSpellings() {
        let container = DatabaseContainerRef.schema(database: "app", schema: "public")
        let preselection = ExportPreselection.tables(fromSidebarSelection: [
            Self.ref("caf\u{E9}", schema: "public"),
            Self.ref("cafe\u{301}", schema: "public"),
        ], grouping: .bySchema)

        #expect(preselection.selects(object: "caf\u{E9}", kind: .table, inContainer: container, isCurrentContainer: false))
        #expect(preselection.selects(object: "cafe\u{301}", kind: .table, inContainer: container, isCurrentContainer: false))
        #expect(preselection.singleTableName == nil)
    }

    @Test("Rows in two spellings of a schema keep two scopes")
    func sidebarSelectionAcrossSchemaSpellingsKeepsBoth() {
        #expect(ExportPreselection.tables(fromSidebarSelection: [
            Self.ref("orders", schema: "caf\u{E9}"),
            Self.ref("orders", schema: "cafe\u{301}"),
        ], grouping: .bySchema).tableScopes.count == 2)
    }

    @Test("Two spellings of a name are two containers")
    func containerSpellingsStayApart() {
        let composed = DatabaseContainerRef.schema(database: "app", schema: "caf\u{E9}")
        let decomposed = DatabaseContainerRef.schema(database: "app", schema: "cafe\u{301}")

        #expect(composed != decomposed)
        #expect(composed.id != decomposed.id)
        #expect(Set([composed, decomposed]).count == 2)
        #expect(DatabaseContainerRef.database("caf\u{E9}") != .database("cafe\u{301}"))
        #expect(composed == .schema(database: "app", schema: "caf\u{E9}", isSystem: true))
    }

    @Test("Containers in two spellings of a database are not one database")
    func databaseSpellingsAreTwoDatabases() {
        let containers: [DatabaseContainerRef] = [
            .schema(database: "caf\u{E9}", schema: "public"),
            .schema(database: "cafe\u{301}", schema: "public"),
        ]

        #expect(ExportPreselection.containers(containers).scopedDatabase == nil)
        #expect(!ExportPreselection.canPreselect(
            containers: containers, activeDatabase: "caf\u{E9}", canReachOtherDatabases: true
        ))
        #expect(!ExportPreselection.canPreselect(
            containers: [.database("cafe\u{301}")], activeDatabase: "caf\u{E9}", canReachOtherDatabases: false
        ))
    }
}
