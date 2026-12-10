import AppKit
@testable import TablePro
@testable import TableProAutocomplete
import Testing

struct CompletionSymbolTests {
    @Test("A table-list name takes its object's symbol, so a sequence is not drawn as a table")
    func relationsTakeTheirObjectSymbol() {
        let sequence = SQLCompletionItem.table("orders_id_seq", relation: SQLCompletionRelation(.sequence))
        let matview = SQLCompletionItem.table("daily_totals", relation: SQLCompletionRelation(.materializedView))

        #expect(sequence.symbolName == ObjectKind.sequence.symbolName)
        #expect(sequence.detail == String(localized: "Sequence"))
        #expect(sequence.kind == .table)
        #expect(matview.symbolName == ObjectKind.materializedView.symbolName)
        #expect(matview.kind == .view)
    }

    @Test("Every kind draws a plain system symbol, never a letter badge")
    func everyKindDrawsAPlainSymbol() {
        let items = SQLCompletionKind.allCases.map { SQLCompletionItem(label: "x", kind: $0) }
        let names = items.map(\.symbolName)

        #expect(names.allSatisfy { NSImage(systemSymbolName: $0, accessibilityDescription: nil) != nil })
        #expect(names.allSatisfy { !$0.hasSuffix(".circle.fill") })
    }

    @Test("Every table type maps to a relation with its own name")
    func everyTableTypeMaps() {
        for type in TableInfo.TableType.allCases {
            let relation = SQLCompletionRelation(type)
            #expect(relation.objectKind == ObjectKind(type))
        }
    }
}
