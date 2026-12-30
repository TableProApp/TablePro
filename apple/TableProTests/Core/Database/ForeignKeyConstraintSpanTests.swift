import Foundation
import Testing

@testable import TablePro

struct ForeignKeyConstraintSpanTests {
    private func info(
        name: String,
        column: String,
        referencedTable: String = "orders",
        referencedColumn: String? = nil
    ) -> ForeignKeyInfo {
        ForeignKeyInfo(
            name: name,
            column: column,
            referencedTable: referencedTable,
            referencedColumn: referencedColumn ?? column
        )
    }

    private func siblings(of column: String, in infos: [ForeignKeyInfo]) -> [ForeignKeyColumnPair]? {
        ForeignKeyConstraintSpan.byColumn(infos)[column]?.siblings
    }

    @Test("A single-column constraint spans one column")
    func singleColumnConstraint() {
        #expect(siblings(of: "order_id", in: [info(name: "fk_order", column: "order_id")])?.isEmpty == true)
    }

    @Test("Each column of a constraint carries the others")
    func compositeConstraint() {
        let infos = [
            info(name: "fk_line", column: "order_id", referencedColumn: "id"),
            info(name: "fk_line", column: "line_no", referencedColumn: "no")
        ]
        #expect(siblings(of: "order_id", in: infos) == [ForeignKeyColumnPair(column: "line_no", referencedColumn: "no")])
        #expect(siblings(of: "line_no", in: infos) == [ForeignKeyColumnPair(column: "order_id", referencedColumn: "id")])
    }

    // `tenant_id` holds one key in the map, and the constraint that loses it there still has to be whole.
    @Test("A column in two constraints never mixes them")
    func columnInTwoConstraints() {
        let infos = [
            info(name: "fk_order", column: "tenant_id", referencedColumn: "tenant"),
            info(name: "fk_order", column: "order_id", referencedColumn: "id"),
            info(name: "fk_user", column: "tenant_id", referencedTable: "users", referencedColumn: "tenant"),
            info(name: "fk_user", column: "user_id", referencedTable: "users", referencedColumn: "id")
        ]
        let keys = ForeignKeyConstraintSpan.byColumn(infos)
        #expect(keys["order_id"]?.siblings == [ForeignKeyColumnPair(column: "tenant_id", referencedColumn: "tenant")])
        #expect(keys["user_id"]?.siblings == [ForeignKeyColumnPair(column: "tenant_id", referencedColumn: "tenant")])
        #expect(keys["tenant_id"]?.name == "fk_user")
        #expect(keys["tenant_id"]?.siblings == [ForeignKeyColumnPair(column: "user_id", referencedColumn: "id")])
    }

    @Test("Two constraints on one table stay separate")
    func separateConstraintsOnOneTable() {
        let infos = [
            info(name: "fk_billing", column: "billing_order_id"), info(name: "fk_shipping", column: "shipping_order_id")
        ]
        #expect(siblings(of: "billing_order_id", in: infos)?.isEmpty == true)
    }

    // A driver can reuse a name, so the referenced table has to agree too.
    @Test("The same name against a different table is a different constraint")
    func sameNameDifferentTable() {
        let infos = [
            info(name: "fk", column: "order_id", referencedTable: "orders"),
            info(name: "fk", column: "user_id", referencedTable: "users")
        ]
        #expect(siblings(of: "order_id", in: infos)?.isEmpty == true)
    }

    @Test("An unnamed constraint is read as single-column")
    func unnamedConstraint() {
        let infos = [info(name: "", column: "order_id"), info(name: "", column: "line_no")]
        #expect(siblings(of: "order_id", in: infos)?.isEmpty == true)
    }
}
