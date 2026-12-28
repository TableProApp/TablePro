//
//  ForeignKeyWriteOrderTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct ForeignKeyWriteOrderTests {
    private func key(
        to table: String, schema: String? = nil, database: String? = nil
    ) -> ForeignKeyInfo {
        ForeignKeyInfo(
            name: "fk_\(table)", column: "\(table)_id", referencedTable: table, referencedColumn: "id",
            referencedDatabase: database, referencedSchema: schema
        )
    }

    private func order(
        _ tables: [String], _ keys: [CatalogName: [ForeignKeyInfo]], namespace: String? = nil
    ) -> ForeignKeyWriteOrder {
        ForeignKeyWriteOrder(tables: tables, foreignKeys: keys, namespace: namespace)
    }

    @Test("A parent comes before its children, and tables no key links keep their place")
    func parentsComeFirst() {
        let order = order(
            ["Album", "Artist", "Genre", "Track"],
            ["Album": [key(to: "Artist")], "Track": [key(to: "Album")]]
        )

        #expect(order.groups.map(\.members) == [[1, 0, 3], [2]])
        #expect(order.units(emptyingFirst: false).map(\.members) == [[1], [0], [3], [2]])
    }

    @Test("Tables that are emptied go together with the ones their keys link them to")
    func emptiedTablesGoTogether() {
        let order = order(["Album", "Artist", "Genre"], ["Album": [key(to: "Artist")]])

        #expect(order.units(emptyingFirst: true) == [
            .init(members: [1, 0], needsRelaxedKeys: false),
            .init(members: [2], needsRelaxedKeys: false),
        ])
    }

    @Test("Only the tables of a circle go together, and only they and a self reference need their checks relaxed")
    func circleGoesTogether() {
        let order = order(
            ["artists", "labels", "songs", "staff"],
            [
                "labels": [key(to: "staff")], "staff": [key(to: "labels")],
                "artists": [key(to: "labels")], "songs": [key(to: "songs"), key(to: "artists")],
            ]
        )

        #expect(order.units(emptyingFirst: false) == [
            .init(members: [1, 3], needsRelaxedKeys: true),
            .init(members: [0], needsRelaxedKeys: false),
            .init(members: [2], needsRelaxedKeys: true),
        ])
        #expect(order.units(emptyingFirst: true) == [.init(members: [1, 3, 0, 2], needsRelaxedKeys: true)])
    }

    // SQLite reports `REFERENCES artist(id)` as it was written, for a table named `Artist`.
    @Test("A key that spells its table in another case still orders it")
    func caseOfTheReferenceDoesNotMatter() {
        #expect(order(["Album", "Artist"], ["Album": [key(to: "artist")]]).groups.map(\.members) == [[1, 0]])
    }

    @Test("A key into another schema or database is not a key into the run")
    func keysOutsideTheRunAreLeftOut() {
        let tables = ["Album", "Artist"]
        #expect(order(tables, ["Album": [key(to: "Artist", schema: "shop")]], namespace: "shop").groups.count == 1)
        #expect(order(tables, ["Album": [key(to: "Artist", schema: "old")]], namespace: "shop").groups.count == 2)
        #expect(order(tables, ["Album": [key(to: "Artist", database: "old")]]).groups.count == 2)
    }

    // MARK: - Emptying

    private func link(_ child: String, _ parent: String, column: String, onDelete: String = "NO ACTION") -> ForeignKeyInfo {
        ForeignKeyInfo(
            name: "fk_\(child)_\(column)", column: column, referencedTable: parent, referencedColumn: "id", onDelete: onDelete
        )
    }

    private func offices(managerOnDelete: String = "NO ACTION") -> ForeignKeyWriteOrder {
        order(["Employee", "Office"], [
            "Employee": [link("Employee", "Office", column: "office")],
            "Office": [link("Office", "Employee", column: "manager", onDelete: managerOnDelete)],
        ])
    }

    private func emptying(
        _ order: ForeignKeyWriteOrder,
        only emptied: Set<Int>? = nil,
        clearable: [Int: Set<CatalogName>] = [:],
        on type: DatabaseType = .postgresql
    ) -> ForeignKeyWriteOrder.Emptying {
        order.emptying(
            order.groups[0], only: emptied ?? Set(order.tables.indices), clearable: clearable, databaseType: type
        )
    }

    @Test("A circle opens at the one key that can be NULL")
    func circleOpensAtANullableKey() {
        #expect(emptying(offices(), clearable: [1: ["manager"]])
            == .init(unlinks: [.init(member: 1, columns: ["manager"])], deletes: [0, 1]))
        #expect(emptying(offices(), clearable: [0: ["office"]])
            == .init(unlinks: [.init(member: 0, columns: ["office"])], deletes: [1, 0]))
    }

    @Test("A circle no NULL can open keeps the plain order, with nothing cleared")
    func closedCircleClearsNothing() {
        #expect(emptying(offices()) == .init(unlinks: [], deletes: [1, 0]))
    }

    @Test("SET NULL opens a circle by itself")
    func setNullOpensACircle() {
        let order = offices(managerOnDelete: "SET NULL")
        #expect(order.standingLinks(in: order.groups[0], emptying: [0, 1], databaseType: .mysql).isEmpty)
        #expect(emptying(order) == .init(unlinks: [], deletes: [0, 1]))
    }

    @Test("CASCADE opens a circle only when no key can be cleared")
    func cascadeIsTheLastWay() {
        let order = offices(managerOnDelete: "CASCADE")
        #expect(emptying(order) == .init(unlinks: [], deletes: [0, 1]))
        #expect(emptying(order, clearable: [1: ["manager"]]).unlinks == [.init(member: 1, columns: ["manager"])])
        #expect(order.standingLinks(in: order.groups[0], emptying: [0, 1], databaseType: .mysql).count == 2)
    }

    @Test("A table that keeps its rows keeps its keys")
    func tablesThatStayAreNotCleared() {
        #expect(emptying(offices(), only: [0], clearable: [0: ["office"], 1: ["manager"]]) == .init(unlinks: [], deletes: [0]))
    }

    @Test("A self reference is cleared only where the engine checks each deleted row", arguments: [
        (.mysql, "NO ACTION", true), (.mysql, "CASCADE", true), (.mysql, "SET NULL", false),
        (.mariadb, "RESTRICT", true), (.sqlite, "NO ACTION", false), (.sqlite, "RESTRICT", true), (.sqlite, "SET DEFAULT", true),
        (.cloudflareD1, "RESTRICT", true), (.postgresql, "RESTRICT", false), (.mssql, "NO ACTION", false),
    ] as [(DatabaseType, String, Bool)])
    func selfReferences(type: DatabaseType, onDelete: String, isCleared: Bool) {
        let staff = order(["Employee"], ["Employee": [link("Employee", "Employee", column: "boss", onDelete: onDelete)]])
        let result = emptying(staff, clearable: [0: ["boss"]], on: type)
        #expect(result.deletes == [0])
        #expect(result.unlinks == (isCleared ? [.init(member: 0, columns: ["boss"])] : []))
    }

    @Test("A key of two columns is one link")
    func compositeKey() {
        let rows = ["tenant", "office"].map {
            ForeignKeyInfo(name: "fk", column: $0, referencedTable: "Office", referencedColumn: $0)
        }
        #expect(order(["Employee", "Office"], ["Employee": rows]).links.map(\.columns) == [["tenant", "office"]])
    }
}

struct RowImportFileOrderTests {
    private func order(_ tables: [String], emptying: Set<Int> = [], albumPointsTo parent: String?) -> RowImportFileOrder {
        let keys: [CatalogName: [ForeignKeyInfo]] = parent.map {
            ["Album": [ForeignKeyInfo(name: "fk", column: "p", referencedTable: $0, referencedColumn: "id")]]
        } ?? [:]
        return RowImportFileOrder(
            tables: tables, emptying: emptying,
            order: ForeignKeyWriteOrder(
                tables: RowImportFileOrder.distinctTables(in: tables), foreignKeys: keys, namespace: nil
            )
        )
    }

    @Test("Two files of one table stay together and in their order, after the file of its parent")
    func filesOfOneTableStayInOrder() {
        let order = order(["Album", "Artist", "Album"], albumPointsTo: "Artist")
        #expect(order.files == [1, 0, 2])
        #expect(order.runs(of: 0) == [1, 2])
        #expect(order.runs(of: 1) == [0])
    }

    @Test("Files whose tables no key links run as they were listed, and nothing is emptied up front")
    func unlinkedFilesKeepTheirOrder() {
        let order = order(["Album", "Genre", "Album"], emptying: [0, 1, 2], albumPointsTo: nil)
        #expect(order.files == [0, 1, 2])
        #expect(order.linkedGroupsToEmpty.isEmpty)
    }

    // The checks are off from the first of them to the last, and a table between the two would go in unchecked.
    @Test("Two files of a table that points at itself run next to each other")
    func filesOfASelfReferenceStayTogether() {
        #expect(order(["Album", "Genre", "Album"], albumPointsTo: "Album").files == [0, 2, 1])
    }

    @Test("Only the linked tables that ask for it are emptied up front")
    func onlyLinkedTablesAreEmptiedFirst() {
        let all = order(["Album", "Artist", "Genre"], emptying: [0, 1, 2], albumPointsTo: "Artist")
        #expect(all.linkedGroupsToEmpty.map(\.members) == [[1, 0]])
        #expect(all.emptied == [0, 1, 2])

        let child = order(["Album", "Artist"], emptying: [0], albumPointsTo: "Artist")
        #expect(child.emptied == [0])
        #expect(child.emptyingRuns(of: 0) == [1])
        #expect(child.emptyingRuns(of: 1).isEmpty)
    }
}
