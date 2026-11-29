//
//  ERDiagramGraphBuilderTests.swift
//  TableProTests
//
//  Tests relationship cardinality inference and junction-table detection.
//

import Foundation
@testable import TablePro
import Testing

struct ERDiagramGraphBuilderTests {
    private func column(
        _ name: String,
        type: String = "integer",
        nullable: Bool = false,
        primaryKey: Bool = false
    ) -> ColumnInfo {
        ColumnInfo(name: name, dataType: type, isNullable: nullable, isPrimaryKey: primaryKey)
    }

    private func foreignKey(
        _ name: String = "fk",
        column: String,
        references table: String,
        _ refColumn: String = "id"
    ) -> ForeignKeyInfo {
        ForeignKeyInfo(name: name, column: column, referencedTable: table, referencedColumn: refColumn)
    }

    private func uniqueIndex(_ name: String, columns: [String]) -> IndexInfo {
        IndexInfo(name: name, columns: columns, isUnique: true, isPrimary: false, type: "BTREE")
    }

    private func cardinality(from table: String, in graph: ERDiagramGraph) -> ERCardinality? {
        graph.edges.first { $0.fromTable == table && $0.cardinality != .manyToMany }?.cardinality
    }

    private func isJunction(_ table: String, in graph: ERDiagramGraph) -> Bool {
        guard let node = graph.nodes.first(where: { $0.tableName == table }) else { return false }
        return node.isJunctionTable
    }

    @Test("A key spelled in another case than the catalog, as SQLite reports one, still draws its edge")
    func referenceSpellingFollowsTheCatalog() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "Parent": [column("ID", primaryKey: true)],
                "child": [column("id", primaryKey: true), column("Parent_Id")]
            ],
            allForeignKeys: ["child": [foreignKey(column: "parent_id", references: "parent", "id")]]
        )

        #expect(graph.edges.map { edge in
            edge.columns.map { "\(edge.fromTable).\($0.from) -> \(edge.toTable).\($0.to)" }.joined()
        } == [
            "child.Parent_Id -> Parent.ID"
        ])
        #expect(graph.nodes.first { $0.tableName == "child" }?.columns.first { $0.name == "Parent_Id" }?.isForeignKey == true)
    }

    // MARK: - Composite Keys

    private func shipmentColumns(lineNoNullable: Bool = false, primaryKey: Bool = false) -> [CatalogName: [ColumnInfo]] {
        [
            "order_lines": [column("order_id", primaryKey: true), column("line_no", primaryKey: true)],
            "shipments": [
                column("id", primaryKey: !primaryKey),
                column("order_id", primaryKey: primaryKey),
                column("line_no", nullable: lineNoNullable, primaryKey: primaryKey)
            ]
        ]
    }

    private var shipmentKey: [CatalogName: [ForeignKeyInfo]] {
        ["shipments": [
            foreignKey("fk_shipments_line", column: "order_id", references: "order_lines", "order_id"),
            foreignKey("fk_shipments_line", column: "line_no", references: "order_lines", "line_no")
        ]]
    }

    @Test("A composite key is one relationship holding its column pairs in key order")
    func compositeKeyIsOneEdge() throws {
        let graph = ERDiagramGraphBuilder.build(allColumns: shipmentColumns(), allForeignKeys: shipmentKey)

        let edge = try #require(graph.edges.first)
        #expect(graph.edges.count == 1)
        #expect(edge.fkName == "fk_shipments_line")
        #expect(edge.columns == [
            ERColumnPair(from: "order_id", to: "order_id"),
            ERColumnPair(from: "line_no", to: "line_no")
        ])
        #expect(edge.cardinality == .manyToOne)
    }

    @Test("A composite key that is the table's whole primary key is one-to-one")
    func compositeKeyOnThePrimaryKeyIsOneToOne() {
        let graph = ERDiagramGraphBuilder.build(allColumns: shipmentColumns(primaryKey: true), allForeignKeys: shipmentKey)
        #expect(cardinality(from: "shipments", in: graph) == .oneToOne)
    }

    @Test("A composite key covering a composite unique index is one-to-one")
    func compositeKeyOnAUniqueIndexIsOneToOne() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: shipmentColumns(),
            allForeignKeys: shipmentKey,
            allIndexes: ["shipments": [uniqueIndex("uq_line", columns: ["line_no", "order_id"])]]
        )
        #expect(cardinality(from: "shipments", in: graph) == .oneToOne)
    }

    @Test("A composite key with one nullable column needs no parent row, so it is optional")
    func compositeKeyWithANullableColumnIsOptional() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: shipmentColumns(lineNoNullable: true),
            allForeignKeys: shipmentKey
        )
        #expect(cardinality(from: "shipments", in: graph) == .zeroOrManyToOne)
    }

    @Test("Two keys with no name to one table are two relationships, each with an id of its own")
    func unnamedKeysKeepTheirOwnIdentity() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "orders": [column("id", primaryKey: true), column("buyer_id"), column("seller_id")]
            ],
            allForeignKeys: ["orders": [
                foreignKey("", column: "buyer_id", references: "users"),
                foreignKey("", column: "seller_id", references: "users")
            ]]
        )

        #expect(graph.edges.count == 2)
        #expect(Set(graph.edges.map { $0.id }).count == 2)
    }

    @Test("Keys whose names and targets join to the same dotted text are still two relationships")
    func dottedNamesKeepTheirOwnIdentity() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "c": [column("id", primaryKey: true)],
                "b.c": [column("id", primaryKey: true)],
                "child": [column("id", primaryKey: true), column("x"), column("y")]
            ],
            allForeignKeys: ["child": [
                foreignKey("a.b", column: "x", references: "c"),
                foreignKey("a", column: "y", references: "b.c")
            ]]
        )

        #expect(graph.edges.count == 2)
        #expect(Set(graph.edges.map { $0.id }).count == 2)
    }

    @Test("A composite key keeps two columns whose names differ only in Unicode form")
    func compositeKeyKeepsByteDistinctColumns() throws {
        let composed = "\u{E9}"
        let decomposed = "e\u{301}"
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "parent": [column(composed, primaryKey: true), column(decomposed, primaryKey: true)],
                "child": [column("id", primaryKey: true), column(composed), column(decomposed)]
            ],
            allForeignKeys: ["child": [
                foreignKey("fk_child", column: composed, references: "parent", composed),
                foreignKey("fk_child", column: decomposed, references: "parent", decomposed)
            ]]
        )

        let edge = try #require(graph.edges.first)
        #expect(edge.columns.count == 2)
    }

    @Test("A key on one column of a two-column primary key stays many-to-one, though the names differ only in Unicode form")
    func byteDistinctPrimaryKeyIsTwoColumns() {
        let composed = "\u{E9}"
        let decomposed = "e\u{301}"
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "audit": [column(composed, primaryKey: true), column(decomposed, primaryKey: true)]
            ],
            allForeignKeys: ["audit": [foreignKey(column: composed, references: "users")]]
        )
        #expect(cardinality(from: "audit", in: graph) == .manyToOne)
    }

    @Test("A key that draws no edge is recorded by name, so a new key never reuses it")
    func undrawnKeysAreRecorded() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "orders": [column("id", primaryKey: true), column("user_id"), column("region_id")]
            ],
            allForeignKeys: ["orders": [
                ForeignKeyInfo(
                    name: "fk_orders_crm_user", column: "user_id", referencedTable: "users",
                    referencedColumn: "id", referencedSchema: "crm"
                ),
                foreignKey("fk_orders_region", column: "region_id", references: "regions")
            ]],
            isLocal: { $0.referencedSchema == nil }
        )

        #expect(graph.edges.isEmpty)
        #expect(graph.undrawnForeignKeyNames["orders"] == ["fk_orders_crm_user", "fk_orders_region"])
    }

    // MARK: - Cardinality

    @Test("Primary-key foreign key that is NOT NULL is one-to-one")
    func primaryKeyFKIsOneToOne() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "user_settings": [column("user_id", nullable: false, primaryKey: true)]
            ],
            allForeignKeys: ["user_settings": [foreignKey(column: "user_id", references: "users")]]
        )
        #expect(cardinality(from: "user_settings", in: graph) == .oneToOne)
    }

    @Test("Single-column unique index on a NOT NULL foreign key is one-to-one")
    func uniqueIndexedFKIsOneToOne() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "profiles": [column("id", primaryKey: true), column("user_id", nullable: false)]
            ],
            allForeignKeys: ["profiles": [foreignKey(column: "user_id", references: "users")]],
            allIndexes: ["profiles": [uniqueIndex("uq_user", columns: ["user_id"])]]
        )
        #expect(cardinality(from: "profiles", in: graph) == .oneToOne)
    }

    @Test("Unique index on a nullable foreign key is zero-or-one-to-one")
    func nullableUniqueFKIsZeroOrOneToOne() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "profiles": [column("id", primaryKey: true), column("user_id", nullable: true)]
            ],
            allForeignKeys: ["profiles": [foreignKey(column: "user_id", references: "users")]],
            allIndexes: ["profiles": [uniqueIndex("uq_user", columns: ["user_id"])]]
        )
        #expect(cardinality(from: "profiles", in: graph) == .zeroOrOneToOne)
    }

    @Test("Non-unique NOT NULL foreign key is many-to-one")
    func notNullNonUniqueFKIsManyToOne() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "orders": [column("id", primaryKey: true), column("user_id", nullable: false)]
            ],
            allForeignKeys: ["orders": [foreignKey(column: "user_id", references: "users")]]
        )
        #expect(cardinality(from: "orders", in: graph) == .manyToOne)
    }

    @Test("Non-unique nullable foreign key is zero-or-many-to-one")
    func nullableNonUniqueFKIsZeroOrManyToOne() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "orders": [column("id", primaryKey: true), column("user_id", nullable: true)]
            ],
            allForeignKeys: ["orders": [foreignKey(column: "user_id", references: "users")]]
        )
        #expect(cardinality(from: "orders", in: graph) == .zeroOrManyToOne)
    }

    @Test("Composite unique index does not make a single column one-to-one")
    func compositeUniqueIndexIsNotOneToOne() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "memberships": [
                    column("id", primaryKey: true),
                    column("user_id", nullable: false),
                    column("org_id", nullable: false)
                ]
            ],
            allForeignKeys: ["memberships": [foreignKey(column: "user_id", references: "users")]],
            allIndexes: ["memberships": [uniqueIndex("uq_user_org", columns: ["user_id", "org_id"])]]
        )
        #expect(cardinality(from: "memberships", in: graph) == .manyToOne)
    }

    @Test("A partial unique index does not make a column one-to-one")
    func partialUniqueIndexIsNotOneToOne() {
        let partialIndex = IndexInfo(
            name: "uq_active_user",
            columns: ["user_id"],
            isUnique: true,
            isPrimary: false,
            type: "BTREE",
            whereClause: "deleted_at IS NULL"
        )
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "profiles": [column("id", primaryKey: true), column("user_id", nullable: false)]
            ],
            allForeignKeys: ["profiles": [foreignKey(column: "user_id", references: "users")]],
            allIndexes: ["profiles": [partialIndex]]
        )
        #expect(cardinality(from: "profiles", in: graph) == .manyToOne)
    }

    @Test("A foreign key that is only part of a composite primary key is many-to-one")
    func compositePrimaryKeyMemberIsNotOneToOne() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "audit": [
                    column("user_id", nullable: false, primaryKey: true),
                    column("seq", nullable: false, primaryKey: true)
                ]
            ],
            allForeignKeys: ["audit": [foreignKey(column: "user_id", references: "users")]]
        )
        #expect(cardinality(from: "audit", in: graph) == .manyToOne)
    }

    @Test("Junction edges are many-to-one in the expanded graph")
    func junctionEdgesAreManyToOne() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "roles": [column("id", primaryKey: true)],
                "user_roles": [
                    column("user_id", nullable: false, primaryKey: true),
                    column("role_id", nullable: false, primaryKey: true)
                ]
            ],
            allForeignKeys: ["user_roles": [
                foreignKey("fk_user", column: "user_id", references: "users"),
                foreignKey("fk_role", column: "role_id", references: "roles")
            ]]
        )
        let junctionEdges = graph.edges.filter { $0.fromTable == "user_roles" }
        #expect(junctionEdges.count == 2)
        #expect(junctionEdges.allSatisfy { $0.cardinality == .manyToOne })
    }

    @Test("Missing column metadata falls back to zero-or-many-to-one")
    func missingColumnFallsBack() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "orders": [column("id", primaryKey: true)]
            ],
            allForeignKeys: ["orders": [foreignKey(column: "user_id", references: "users")]]
        )
        #expect(cardinality(from: "orders", in: graph) == .zeroOrManyToOne)
    }

    // MARK: - Junction detection

    @Test("A table whose composite PK is two FKs is a junction table")
    func junctionTableDetected() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "roles": [column("id", primaryKey: true)],
                "user_roles": [
                    column("user_id", primaryKey: true),
                    column("role_id", primaryKey: true)
                ]
            ],
            allForeignKeys: ["user_roles": [
                foreignKey("fk_user", column: "user_id", references: "users"),
                foreignKey("fk_role", column: "role_id", references: "roles")
            ]]
        )
        #expect(isJunction("user_roles", in: graph))
        #expect(graph.manyToManyEdges.count == 1)
        let mn = graph.manyToManyEdges.first
        #expect(mn?.cardinality == .manyToMany)
        #expect([mn?.fromTable, mn?.toTable].compactMap { $0 }.sorted() == ["roles", "users"])
    }

    @Test("Composite PK with only one FK column is not a junction table")
    func partialFKCompositePKIsNotJunction() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "audit": [
                    column("user_id", primaryKey: true),
                    column("seq", primaryKey: true)
                ]
            ],
            allForeignKeys: ["audit": [foreignKey("fk_user", column: "user_id", references: "users")]]
        )
        #expect(!isJunction("audit", in: graph))
        #expect(graph.manyToManyEdges.isEmpty)
    }

    @Test("Two FK columns referencing the same table is not a junction table")
    func twoFKsSameTargetIsNotJunction() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "friendships": [
                    column("from_user", primaryKey: true),
                    column("to_user", primaryKey: true)
                ]
            ],
            allForeignKeys: ["friendships": [
                foreignKey("fk_from", column: "from_user", references: "users"),
                foreignKey("fk_to", column: "to_user", references: "users")
            ]]
        )
        #expect(!isJunction("friendships", in: graph))
        #expect(graph.manyToManyEdges.isEmpty)
    }

    @Test("A regular table with a non-PK foreign key is not a junction table")
    func regularTableIsNotJunction() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "orders": [column("id", primaryKey: true), column("user_id", nullable: false)]
            ],
            allForeignKeys: ["orders": [foreignKey(column: "user_id", references: "users")]]
        )
        #expect(!isJunction("orders", in: graph))
        #expect(graph.manyToManyEdges.isEmpty)
    }

    // MARK: - Projection

    @Test("Collapsing junctions hides the junction node and shows a many-to-many edge")
    func collapsedProjectionHidesJunction() {
        let graph = ERDiagramGraphBuilder.build(
            allColumns: [
                "users": [column("id", primaryKey: true)],
                "roles": [column("id", primaryKey: true)],
                "user_roles": [
                    column("user_id", primaryKey: true),
                    column("role_id", primaryKey: true)
                ]
            ],
            allForeignKeys: ["user_roles": [
                foreignKey("fk_user", column: "user_id", references: "users"),
                foreignKey("fk_role", column: "role_id", references: "roles")
            ]]
        )

        let collapsed = graph.projected(collapseJunctions: true)
        #expect(!collapsed.nodes.contains { $0.tableName == "user_roles" })
        #expect(collapsed.edges.count == 1)
        #expect(collapsed.edges.first?.cardinality == .manyToMany)

        let expanded = graph.projected(collapseJunctions: false)
        #expect(expanded.nodes.contains { $0.tableName == "user_roles" })
        #expect(expanded.edges.count == 2)
        #expect(!expanded.edges.contains { $0.cardinality == .manyToMany })
    }

    // MARK: - Order

    @Test("Edges come out in table order, not in the order a dictionary happens to hold them")
    func edgesFollowTableOrder() {
        let tables = (0..<16).map { String(format: "t%02d", $0) }
        var columns: [CatalogName: [ColumnInfo]] = ["parent": [column("id", primaryKey: true)]]
        var foreignKeys: [CatalogName: [ForeignKeyInfo]] = [:]
        for table in tables {
            columns[CatalogName(table)] = [column("id", primaryKey: true), column("parent_id")]
            foreignKeys[CatalogName(table)] = [foreignKey("\(table)_fk", column: "parent_id", references: "parent")]
        }

        let graph = ERDiagramGraphBuilder.build(allColumns: columns, allForeignKeys: foreignKeys)

        #expect(graph.edges.map { $0.fromTable } == tables)
    }
}
