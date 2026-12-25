//
//  DatabaseTreeSelectionTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct DatabaseTreeSelectionTests {
    private func makeTable(_ name: String, schema: String? = nil) -> TableInfo {
        TableInfo(name: name, type: .table, rowCount: nil, schema: schema)
    }

    @Test("Same table name in different databases produces distinct refs")
    func sameNameDifferentDatabaseIsDistinct() {
        let table = makeTable("users")
        let inDb1 = DatabaseTreeTableRef(database: "db1", schema: nil, table: table)
        let inDb2 = DatabaseTreeTableRef(database: "db2", schema: nil, table: table)

        #expect(inDb1 != inDb2)
        #expect(inDb1.id != inDb2.id)
        #expect(Set([inDb1, inDb2]).count == 2)
    }

    @Test("Same public schema in different databases produces distinct refs")
    func samePublicSchemaDifferentDatabaseIsDistinct() {
        let table = makeTable("users", schema: "public")
        let inDb1 = DatabaseTreeTableRef(database: "db1", schema: "public", table: table)
        let inDb2 = DatabaseTreeTableRef(database: "db2", schema: "public", table: table)

        #expect(inDb1 != inDb2)
        #expect(Set([inDb1, inDb2]).count == 2)
    }
}

struct DatabaseTreeTemporarySelectionTests {
    @Test("A temporary row opens its table but hands the Table menu nothing to act on")
    func temporaryRowOpensButIsNotCommandable() {
        let table = TableInfo(name: "scratch", type: .table, rowCount: nil, schema: "pg_temp_3")
        let ref = DatabaseTreeTableRef(database: "app", schema: nil, table: table)
        let node = DatabaseTreeNode(id: DatabaseTreeNode.temporaryTableId(ref), kind: .temporaryTable(ref))

        #expect(DatabaseTreeSelection.isSelectable(node.kind))
        #expect(!DatabaseTreeSelection.isSelectable(.temporarySection))
        #expect(DatabaseTreeSelection.tableRef(of: node) == ref)
        #expect(DatabaseTreeSelection.openableRefs(of: [node]) == [ref])
        #expect(DatabaseTreeSelection.tableRefs(of: [node]).isEmpty)
    }
}
