import Foundation
@testable import TableProAutocomplete
import Testing

struct SQLCompletionRelationTests {
    @Test("An indexed name keeps what it is through ranking")
    func indexKeepsTheRelation() {
        let index = SQLCompletionNameIndex(relations: [
            ("orders", .table), ("orders_id_seq", .sequence), ("order_totals", .materializedView)
        ])

        #expect(index.item(at: 1).relation == .sequence)
        #expect(index.item(at: 1).kind == .table)
        #expect(index.item(at: 2).relation == .materializedView)
        #expect(index.item(at: 2).kind == .view)
    }

    @Test("The table list's old view flag still reads as a table or a view")
    func viewFlagMapsToRelations() {
        let index = SQLCompletionNameIndex(tables: [("orders", false), ("active", true)])

        #expect(index.item(at: 0).relation == .table)
        #expect(index.item(at: 1).relation == .view)
    }

    @Test("A recased suggestion keeps its relation")
    func recasingKeepsTheRelation() {
        let item = SQLCompletionItem.table("ORDERS_ID_SEQ", relation: .sequence)

        #expect(item.recased(label: "orders_id_seq", insertText: "orders_id_seq").relation == .sequence)
    }
}
