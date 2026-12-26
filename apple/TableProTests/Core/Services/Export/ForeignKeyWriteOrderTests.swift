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
        #expect(order(["Album", "Artist", "Album"], albumPointsTo: "Artist") == RowImportFileOrder(files: [1, 0, 2]))
    }

    @Test("Files whose tables no key links run as they were listed, and nothing is emptied up front")
    func unlinkedFilesKeepTheirOrder() {
        let order = order(["Album", "Genre", "Album"], emptying: [0, 1, 2], albumPointsTo: nil)
        #expect(order == RowImportFileOrder(files: [0, 1, 2]))
    }

    @Test("Only the linked tables that ask for it are emptied up front, children first")
    func childrenAreEmptiedFirst() {
        #expect(
            order(["Album", "Artist", "Genre"], emptying: [0, 1, 2], albumPointsTo: "Artist")
                == RowImportFileOrder(files: [1, 0, 2], emptiedFirst: [0, 1])
        )
        #expect(
            order(["Album", "Artist"], emptying: [0], albumPointsTo: "Artist")
                == RowImportFileOrder(files: [1, 0], emptiedFirst: [0])
        )
    }
}
