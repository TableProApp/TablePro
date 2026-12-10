//
//  QueryContainerRebindingTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct QueryContainerRebindingTests {
    private func context(database: String, schema: String?) -> TabTableContext {
        var context = TabTableContext()
        context.databaseName = database
        context.schemaName = schema
        return context
    }

    @Test("Another database drops the schema that belonged to the old one")
    func databaseRebindDropsTheSchema() {
        var bound = context(database: "db1", schema: "sales")

        QueryContainerRebinding.rebind(&bound, to: "db2", target: .database)

        #expect(bound.databaseName == "db2")
        #expect(bound.schemaName == nil)
    }

    @Test("Another schema keeps the database")
    func schemaRebindKeepsTheDatabase() {
        var bound = context(database: "ORCL", schema: "HR")

        QueryContainerRebinding.rebind(&bound, to: "SCOTT", target: .schema)

        #expect(bound.databaseName == "ORCL")
        #expect(bound.schemaName == "SCOTT")
    }

    private static let tab = UUID()

    private func route(
        _ target: ContainerSwitchTarget,
        type: TabType = .query,
        switchable: [ContainerSwitchTarget] = [.database, .schema],
        scopes: Bool = true
    ) -> QueryContainerRebinding.Route {
        QueryContainerRebinding.route(
            picking: target, selectedTab: (Self.tab, type), switchable: switchable, schemaScopesNames: scopes
        )
    }

    // The schema pick moved the window while a moved tab kept running in its own schema.
    @Test("A schema that scopes SQL moves a focused query tab, and the engine's only container always does")
    func schemaPickMovesTheTab() {
        #expect(route(.schema) == .rebindTab(Self.tab))
        #expect(route(.schema, switchable: [.schema]) == .rebindTab(Self.tab))
        #expect(route(.schema, switchable: [.schema], scopes: false) == .rebindTab(Self.tab))
        #expect(route(.database, switchable: [.database]) == .rebindTab(Self.tab))
    }

    @Test("A database pick moves a focused query tab whether or not its schemas scope SQL")
    func databasePickMovesTheTab() {
        #expect(route(.database) == .rebindTab(Self.tab))
        #expect(route(.database, scopes: false) == .rebindTab(Self.tab))
    }

    // Before the window landed, a PostgreSQL tab reran on its own connection there, with a schema another tab had set.
    @Test("A database move waits for the user's next run where schemas scope SQL, and nothing else does")
    func databaseMoveHoldsTheRerun() {
        #expect(!QueryContainerRebinding.rerunsAtOnce(after: .database, schemaScopesNames: true))
        #expect(QueryContainerRebinding.rerunsAtOnce(after: .database, schemaScopesNames: false))
        #expect(QueryContainerRebinding.rerunsAtOnce(after: .schema, schemaScopesNames: true))
        #expect(QueryContainerRebinding.rerunsAtOnce(after: nil, schemaScopesNames: true))
    }

    // SQL Server keeps resolving unqualified names in the user's default schema whatever schema is picked.
    @Test("A schema that scopes nothing the tab runs stays the window's")
    func nonScopingSchemaBrowses() {
        #expect(route(.schema, scopes: false) == .browse)
    }

    @Test("Any other tab, no tab, or a dimension the engine does not switch moves the window instead")
    func otherPicksBrowse() {
        #expect(route(.database, type: .table) == .browse)
        #expect(route(.database, switchable: [.schema]) == .browse)
        #expect(route(.database, switchable: []) == .browse)
        #expect(QueryContainerRebinding.route(
            picking: .database, selectedTab: nil, switchable: [.database], schemaScopesNames: false
        ) == .browse)
    }
}
