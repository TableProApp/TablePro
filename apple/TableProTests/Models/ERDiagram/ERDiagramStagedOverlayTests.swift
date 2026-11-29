// A table edited in the diagram is drawn from its working copy until the save lands, so what is
// about to change stays visible and marked.

import Foundation
@testable import TablePro
import Testing

@MainActor
struct ERDiagramStagedOverlayTests {
    private func savedGraph() -> ERDiagramGraph {
        ERDiagramGraphBuilder.build(
            allColumns: [
                "customers": [
                    ColumnInfo(name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true),
                    ColumnInfo(name: "email", dataType: "text", isNullable: true, isPrimaryKey: false)
                ],
                "orders": [
                    ColumnInfo(name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true),
                    ColumnInfo(name: "customer_id", dataType: "integer", isNullable: false, isPrimaryKey: false),
                    ColumnInfo(name: "shipper_id", dataType: "integer", isNullable: true, isPrimaryKey: false)
                ],
                "shippers": [ColumnInfo(name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true)]
            ],
            allForeignKeys: [
                "orders": [
                    ForeignKeyInfo(name: "orders_shipper_fk", column: "shipper_id", referencedTable: "shippers", referencedColumn: "id")
                ]
            ]
        )
    }

    private func manager(
        for table: String,
        in graph: ERDiagramGraph,
        foreignKeys read: [ForeignKeyInfo]? = nil
    ) -> StructureChangeManager {
        let manager = StructureChangeManager()
        let node = graph.nodes.first { $0.tableName == table }
        let foreignKeys = read ?? graph.edges.filter { $0.fromTable == table }.flatMap { edge in
            edge.columns.map {
                ForeignKeyInfo(name: edge.fkName, column: $0.from, referencedTable: edge.toTable, referencedColumn: $0.to)
            }
        }
        manager.loadSchema(
            tableName: table,
            columns: (node?.columns ?? []).map {
                ColumnInfo(name: $0.name, dataType: $0.dataType, isNullable: $0.isNullable, isPrimaryKey: $0.isPrimaryKey)
            },
            indexes: [],
            foreignKeys: foreignKeys,
            primaryKey: (node?.columns ?? []).filter(\.isPrimaryKey).map(\.name)
        )
        return manager
    }

    @Test("Nothing staged draws the saved graph unchanged")
    func nothingStagedKeepsTheSavedGraph() {
        let graph = savedGraph()
        let overlaid = ERDiagramStagedOverlay.apply([:], to: graph)

        let savedIds = graph.edges.map { $0.id }
        #expect(overlaid.edges.map { $0.id } == savedIds)
        let columns = overlaid.nodes.flatMap { $0.columns }
        #expect(columns.allSatisfy { $0.stagedEdit == nil })
    }

    @Test("A staged key is drawn as an added edge, and a dropped key stays drawn, marked")
    func stagedKeysAreMarked() throws {
        let graph = savedGraph()
        let orders = manager(for: "orders", in: graph)
        var foreignKey = EditableForeignKeyDefinition.placeholder()
        foreignKey.name = "fk_orders_customer_id"
        foreignKey.columns = ["customer_id"]
        foreignKey.referencedTable = "customers"
        foreignKey.referencedColumns = ["id"]
        orders.addForeignKey(foreignKey)
        let shipper = try #require(orders.workingForeignKeys.first { $0.name == "orders_shipper_fk" })
        orders.deleteForeignKey(id: shipper.id)

        let overlaid = ERDiagramStagedOverlay.apply(
            ["orders": ERDiagramStagedOverlay.TableEdits(orders)], to: graph
        )

        let added = try #require(overlaid.edges.first { $0.fkName == "fk_orders_customer_id" })
        #expect(added.stagedEdit == .added)
        #expect(added.toTable == "customers")
        #expect(added.cardinality == .manyToOne)
        let dropped = try #require(overlaid.edges.first { $0.fkName == "orders_shipper_fk" })
        #expect(dropped.stagedEdit == .dropped)
        let saved = try #require(graph.edges.first { $0.fkName == "orders_shipper_fk" })
        #expect(dropped.id == saved.id)
    }

    @Test("A staged composite key draws one edge holding its column pairs in key order, marked added")
    func stagedCompositeKeyDrawsOneEdge() {
        let graph = savedGraph()
        let orders = manager(for: "orders", in: graph)
        var foreignKey = EditableForeignKeyDefinition.placeholder()
        foreignKey.name = "fk_orders_customer"
        foreignKey.columns = ["customer_id", "shipper_id"]
        foreignKey.referencedTable = "customers"
        foreignKey.referencedColumns = ["id", "email"]
        orders.addForeignKey(foreignKey)

        let overlaid = ERDiagramStagedOverlay.apply(
            ["orders": ERDiagramStagedOverlay.TableEdits(orders)], to: graph
        )

        let edges = overlaid.edges.filter { $0.fkName == "fk_orders_customer" }
        #expect(edges.count == 1)
        #expect(edges.first?.columns.map { "\($0.from)->\($0.to)" } == ["customer_id->id", "shipper_id->email"])
        #expect(edges.allSatisfy { $0.stagedEdit == .added && $0.toTable == "customers" })
        // shipper_id can be null, so under MATCH SIMPLE the key needs no parent row.
        #expect(edges.first?.cardinality == .zeroOrManyToOne)
    }

    @Test("Added, renamed and dropped columns are marked on their table")
    func stagedColumnsAreMarked() throws {
        let graph = savedGraph()
        let customers = manager(for: "customers", in: graph)
        var notes = EditableColumnDefinition.placeholder()
        notes.name = "notes"
        notes.dataType = "text"
        customers.addColumn(notes)
        var email = try #require(customers.workingColumns.first { $0.name == "email" })
        email.name = "contact_email"
        customers.updateColumn(id: email.id, with: email)
        let id = try #require(customers.workingColumns.first { $0.name == "id" })
        customers.deleteColumn(id: id.id)

        let overlaid = ERDiagramStagedOverlay.apply(
            ["customers": ERDiagramStagedOverlay.TableEdits(customers)], to: graph
        )
        let node = try #require(overlaid.nodes.first { $0.tableName == "customers" })

        #expect(node.columns.map { $0.name } == ["id", "contact_email", "notes"])
        #expect(node.columns.map { $0.stagedEdit } == [.dropped, .modified, .added])
        #expect(node.id == graph.nodeIndex["customers"])
    }

    @Test("A renamed key column keeps its key badge, and its relationship shows the new name")
    func renamedKeyColumnKeepsItsKey() throws {
        let graph = savedGraph()
        let orders = manager(for: "orders", in: graph)
        var shipper = try #require(orders.workingColumns.first { $0.name == "shipper_id" })
        shipper.name = "carrier_id"
        orders.updateColumn(id: shipper.id, with: shipper)

        let overlaid = ERDiagramStagedOverlay.apply(["orders": ERDiagramStagedOverlay.TableEdits(orders)], to: graph)

        let node = try #require(overlaid.nodes.first { $0.tableName == "orders" })
        #expect(node.columns.first { $0.name == "carrier_id" }?.isForeignKey == true)
        let edge = try #require(overlaid.edges.first { $0.fkName == "orders_shipper_fk" })
        #expect(edge.fromColumns == ["carrier_id"])
    }

    @Test("A key added in place of a dropped one with the same name is its own relationship")
    func replacementKeyHasItsOwnIdentity() throws {
        let graph = savedGraph()
        let orders = manager(for: "orders", in: graph)
        let shipper = try #require(orders.workingForeignKeys.first { $0.name == "orders_shipper_fk" })
        orders.deleteForeignKey(id: shipper.id)
        var replacement = EditableForeignKeyDefinition.placeholder()
        replacement.name = "orders_shipper_fk"
        replacement.columns = ["shipper_id"]
        replacement.referencedTable = "customers"
        replacement.referencedColumns = ["id"]
        orders.addForeignKey(replacement)

        let overlaid = ERDiagramStagedOverlay.apply(["orders": ERDiagramStagedOverlay.TableEdits(orders)], to: graph)
        let drawn = overlaid.edges.filter { $0.fkName == "orders_shipper_fk" }

        #expect(drawn.count == 2)
        #expect(Set(drawn.map { $0.id }).count == 2)
        #expect(drawn.first { $0.stagedEdit == .added }?.toTable == "customers")
    }

    @Test("A key added on a table's only primary key column is drawn one-to-one")
    func keyOnThePrimaryKeyIsOneToOne() throws {
        let graph = savedGraph()
        let customers = manager(for: "customers", in: graph)
        var foreignKey = EditableForeignKeyDefinition.placeholder()
        foreignKey.name = "fk_customers_id"
        foreignKey.columns = ["id"]
        foreignKey.referencedTable = "shippers"
        foreignKey.referencedColumns = ["id"]
        customers.addForeignKey(foreignKey)

        let overlaid = ERDiagramStagedOverlay.apply(
            ["customers": ERDiagramStagedOverlay.TableEdits(customers)], to: graph
        )

        #expect(overlaid.edges.first { $0.fkName == "fk_customers_id" }?.cardinality == .oneToOne)
    }

    @Test("An edited junction table is drawn expanded, so its staged keys stay visible")
    func editedJunctionTableStaysExpanded() throws {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [ColumnInfo(name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true)],
                "roles": [ColumnInfo(name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true)],
                "user_roles": [
                    ColumnInfo(name: "user_id", dataType: "integer", isNullable: false, isPrimaryKey: true),
                    ColumnInfo(name: "role_id", dataType: "integer", isNullable: false, isPrimaryKey: true)
                ]
            ],
            allForeignKeys: [
                "user_roles": [
                    ForeignKeyInfo(name: "ur_user", column: "user_id", referencedTable: "users", referencedColumn: "id"),
                    ForeignKeyInfo(name: "ur_role", column: "role_id", referencedTable: "roles", referencedColumn: "id")
                ]
            ]
        )
        let junction = manager(for: "user_roles", in: graph)
        let key = try #require(junction.workingForeignKeys.first { $0.name == "ur_role" })
        junction.deleteForeignKey(id: key.id)

        let collapsed = ERDiagramStagedOverlay.apply(
            ["user_roles": ERDiagramStagedOverlay.TableEdits(junction)], to: graph
        ).projected(collapseJunctions: true)

        #expect(collapsed.nodeIndex["user_roles"] != nil)
        #expect(collapsed.edges.first { $0.fkName == "ur_role" }?.stagedEdit == .dropped)
        #expect(!collapsed.edges.contains { $0.cardinality == .manyToMany })
    }

    @Test("Editing a table keeps a key its driver spells in another case than the catalog, as SQLite does")
    func editedTableKeepsAKeySpelledInAnotherCase() throws {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "Customers": [ColumnInfo(name: "ID", dataType: "integer", isNullable: false, isPrimaryKey: true)],
                "orders": [
                    ColumnInfo(name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true),
                    ColumnInfo(name: "customer_id", dataType: "integer", isNullable: true, isPrimaryKey: false)
                ]
            ],
            allForeignKeys: [
                "orders": [ForeignKeyInfo(name: "fk_orders_0", column: "customer_id", referencedTable: "customers", referencedColumn: "id")]
            ]
        )
        let saved = try #require(graph.edges.first)
        let orders = manager(
            for: "orders",
            in: graph,
            foreignKeys: [ForeignKeyInfo(name: "fk_orders_0", column: "customer_id", referencedTable: "customers", referencedColumn: "id")]
        )
        var notes = EditableColumnDefinition.placeholder()
        notes.name = "notes"
        notes.dataType = "text"
        orders.addColumn(notes)

        let overlaid = ERDiagramStagedOverlay.apply(["orders": ERDiagramStagedOverlay.TableEdits(orders)], to: graph)

        let edge = try #require(overlaid.edges.first { $0.fkName == "fk_orders_0" })
        #expect(edge.id == saved.id)
        #expect(edge.toTable == "Customers")
        #expect(edge.columns == [ERColumnPair(from: "customer_id", to: "ID")])
    }

    @Test("Editing a table draws no line for its key into another schema, though a table here shares the name")
    func editedTableKeepsAForeignSchemaKeyUndrawn() {
        let key = ForeignKeyInfo(
            name: "fk_orders_billing", column: "customer_id", referencedTable: "customers",
            referencedColumn: "id", referencedSchema: "billing"
        )
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "customers": [ColumnInfo(name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true)],
                "orders": [
                    ColumnInfo(name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true),
                    ColumnInfo(name: "customer_id", dataType: "integer", isNullable: true, isPrimaryKey: false)
                ]
            ],
            allForeignKeys: ["orders": [key]],
            isLocal: { $0.referencedSchema == nil }
        )
        let orders = manager(for: "orders", in: graph, foreignKeys: [key])
        var notes = EditableColumnDefinition.placeholder()
        notes.name = "notes"
        notes.dataType = "text"
        orders.addColumn(notes)

        let overlaid = ERDiagramStagedOverlay.apply(["orders": ERDiagramStagedOverlay.TableEdits(orders)], to: graph)

        #expect(graph.edges.isEmpty)
        #expect(overlaid.edges.isEmpty)
    }

    @Test("A staged rename of a referenced column moves the relationships of every table into it")
    func referencedColumnRenameMovesItsRelationships() throws {
        let graph = savedGraph()
        let shippers = manager(for: "shippers", in: graph)
        var id = try #require(shippers.workingColumns.first { $0.name == "id" })
        id.name = "shipper_key"
        shippers.updateColumn(id: id.id, with: id)

        let overlaid = ERDiagramStagedOverlay.apply(["shippers": ERDiagramStagedOverlay.TableEdits(shippers)], to: graph)

        let edge = try #require(overlaid.edges.first { $0.fkName == "orders_shipper_fk" })
        #expect(edge.columns == [ERColumnPair(from: "shipper_id", to: "shipper_key")])
    }

    @Test("A key staged on a new column keeps that column, though a saved one differs from it only in case")
    func stagedKeyOnANewColumnKeepsItsSpelling() throws {
        let graph = savedGraph()
        let orders = manager(for: "orders", in: graph)
        var upper = EditableColumnDefinition.placeholder()
        upper.name = "ID"
        upper.dataType = "integer"
        orders.addColumn(upper)
        var foreignKey = EditableForeignKeyDefinition.placeholder()
        foreignKey.name = "fk_orders_upper"
        foreignKey.columns = ["ID"]
        foreignKey.referencedTable = "customers"
        foreignKey.referencedColumns = ["id"]
        orders.addForeignKey(foreignKey)

        let overlaid = ERDiagramStagedOverlay.apply(["orders": ERDiagramStagedOverlay.TableEdits(orders)], to: graph)

        let edge = try #require(overlaid.edges.first { $0.fkName == "fk_orders_upper" })
        #expect(edge.columns == [ERColumnPair(from: "ID", to: "id")])
        let node = try #require(overlaid.nodes.first { $0.tableName == "orders" })
        #expect(node.columns.first { $0.name == "ID" }?.isForeignKey == true)
        #expect(node.columns.first { $0.name == "id" }?.isForeignKey == false)
    }

    @Test("A key staged after a rename names the columns as they will be, so no rename moves it again")
    func stagedKeyAfterARenameKeepsItsColumns() throws {
        let graph = savedGraph()
        let customers = manager(for: "customers", in: graph)
        var email = try #require(customers.workingColumns.first { $0.name == "email" })
        email.name = "contact"
        customers.updateColumn(id: email.id, with: email)
        var id = try #require(customers.workingColumns.first { $0.name == "id" })
        id.name = "email"
        customers.updateColumn(id: id.id, with: id)
        let orders = manager(for: "orders", in: graph)
        var shipper = try #require(orders.workingColumns.first { $0.name == "shipper_id" })
        shipper.name = "carrier_id"
        orders.updateColumn(id: shipper.id, with: shipper)
        var customer = try #require(orders.workingColumns.first { $0.name == "customer_id" })
        customer.name = "shipper_id"
        orders.updateColumn(id: customer.id, with: customer)
        var foreignKey = EditableForeignKeyDefinition.placeholder()
        foreignKey.name = "fk_orders_customer"
        foreignKey.columns = ["shipper_id"]
        foreignKey.referencedTable = "customers"
        foreignKey.referencedColumns = ["email"]
        orders.addForeignKey(foreignKey)

        let overlaid = ERDiagramStagedOverlay.apply(
            [
                "customers": ERDiagramStagedOverlay.TableEdits(customers),
                "orders": ERDiagramStagedOverlay.TableEdits(orders),
            ],
            to: graph
        )

        let added = try #require(overlaid.edges.first { $0.fkName == "fk_orders_customer" })
        #expect(added.columns == [ERColumnPair(from: "shipper_id", to: "email")])
        let saved = try #require(overlaid.edges.first { $0.fkName == "orders_shipper_fk" })
        #expect(saved.columns == [ERColumnPair(from: "carrier_id", to: "id")])
    }
}
