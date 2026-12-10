import Foundation
import Testing

@testable import TablePro

@MainActor
struct JoinBuilderViewModelTests {
    private func loadedModel(seeding tables: [String]) -> JoinBuilderViewModel {
        let connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
        let model = JoinBuilderViewModel(
            launch: JoinBuilderLaunchRequest(database: "shop", schema: nil, tables: tables),
            connection: connection
        )
        model.adopt(
            JoinBuilderViewModel.Catalog(graph: JoinGraphTests.graph(), columnTypes: [:]),
            scope: DatabaseScope(connectionId: connection.id, database: "shop", schema: nil)
        )
        return model
    }

    @Test("A view in the table list says it is a view; a table the listing missed reads as a table")
    func tablesCarryTheirKind() {
        let connection = TestFixtures.makeConnection(database: "shop", type: .postgresql)
        let model = JoinBuilderViewModel(
            launch: JoinBuilderLaunchRequest(database: "shop", schema: nil, tables: []),
            connection: connection
        )
        model.adopt(
            JoinBuilderViewModel.Catalog(
                graph: JoinGraphTests.graph(),
                columnTypes: [:],
                kinds: ["orders": .table, "order_totals": .view]
            ),
            scope: DatabaseScope(connectionId: connection.id, database: "shop", schema: nil)
        )
        #expect(model.kind(of: "order_totals") == .view)
        #expect(model.kind(of: "orders") == .table)
        #expect(model.kind(of: "customers") == .table)
    }

    @Test("Every row of the table list is keyed by its table, so two tables' same-named columns stay two rows")
    func listRowsAreKeyedByTable() {
        let model = loadedModel(seeding: ["orders", "customers"])

        let rows = model.tableListRows

        #expect(Set(rows).count == rows.count)
        #expect(rows.contains(.column(JoinColumnRef(table: "orders", column: "id"))))
        #expect(rows.contains(.column(JoinColumnRef(table: "customers", column: "id"))))
        let customerRows = rows.drop(while: { $0 != .table("customers") }).dropFirst().prefix(while: { row in
            if case .column = row { return true }
            return false
        })
        #expect(Array(customerRows) == [
            .column(JoinColumnRef(table: "customers", column: "id")),
            .column(JoinColumnRef(table: "customers", column: "name"))
        ])
    }

    @Test("A table that is not picked lists no columns")
    func unpickedTableListsNoColumns() {
        let model = loadedModel(seeding: ["orders"])

        #expect(!model.tableListRows.contains { row in
            if case .column(let column) = row { return column.table != "orders" }
            return false
        })
        #expect(model.tableListRows.contains(.table("customers")))
    }

    @Test("Checking one table's column leaves the same-named column of another table unchecked")
    func checkingIsPerTable() {
        let model = loadedModel(seeding: ["orders", "customers"])
        let customersId = JoinColumnRef(table: "customers", column: "id")
        let ordersId = JoinColumnRef(table: "orders", column: "id")

        model.setSelected(true, column: customersId)

        #expect(model.isSelected(customersId))
        #expect(!model.isSelected(ordersId))

        model.setSelected(true, column: ordersId)
        model.setSelected(false, column: customersId)

        #expect(model.isSelected(ordersId))
        #expect(!model.isSelected(customersId))
    }
}
