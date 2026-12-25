//
//  ChangeReviewTextTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct ChangeReviewTextTests {
    private func shown(_ value: ReviewedValue) -> ReviewedValueText {
        ReviewedValueText(value, nullDisplay: "(null)")
    }

    private func row(_ change: RowChange, inserted: [PluginCellValue]? = nil, columns: [String] = ["id", "name"]) -> ChangeReviewRow {
        ChangeReviewRow(
            source: RowWriteSource(change: change, insertedValues: inserted),
            table: RowWriteTable(
                target: DataWriteTarget(database: "shop", schema: nil, table: "users"),
                columns: columns,
                primaryKeyColumns: ["id"]
            ),
            cells: ChangeReviewCells()
        )
    }

    @Test("NULL, empty text, a default and bytes read as they do in the grid")
    func standInsAreToldApart() {
        #expect(shown(ReviewedValue(value: .null)).text == "(null)")
        #expect(shown(ReviewedValue(value: "")).text == String(localized: "Empty"))
        #expect(shown(ReviewedValue(value: .columnDefault, isExpression: true)).text == String(localized: "DEFAULT"))
        #expect(shown(ReviewedValue(value: .null, isAbsent: true)).text == String(localized: "No Field"))
        #expect(shown(ReviewedValue(value: .bytes(Data([0xDE, 0xAD])))).text == "0xDEAD")
        #expect(shown(ReviewedValue(value: .bytes(Data()))).text == String(localized: "Empty"))
    }

    @Test("Text that spells a stand-in is text")
    func textIsNotAStandIn() {
        let null = shown(ReviewedValue(value: .text("(null)")))
        let keyword = shown(ReviewedValue(value: .text("DEFAULT")))

        #expect(!null.isPlaceholder)
        #expect(shown(ReviewedValue(value: .null)).isPlaceholder)
        #expect(null.spoken == "(null)")
        #expect(shown(ReviewedValue(value: .null)).spoken == String(localized: "No value (NULL)"))
        #expect(keyword.text == "DEFAULT")
    }

    @Test("A long value is cut and says so, and the whole of it is still there")
    func longValueIsCut() {
        let long = String(repeating: "x", count: ReviewedValueText.detailLimit + 1)
        let lines = String(repeating: "a\n", count: ReviewedValueText.detailLineLimit + 1)
        let fits = String(repeating: "x", count: ReviewedValueText.detailLimit)

        #expect(shown(ReviewedValue(value: .text(long))).isCut)
        #expect(shown(ReviewedValue(value: .text(lines))).isCut)
        #expect(!shown(ReviewedValue(value: .text(fits))).isCut)
        #expect(ReviewedValueText.full(ReviewedValue(value: .text(long))) == long)
        #expect(shown(ReviewedValue(value: .bytes(Data(count: 1_000)))).isCut)
    }

    @Test("An edited row's line names it by its key and gives each old and new value")
    func updateLine() {
        let change = RowChange(
            rowID: .existing(0),
            type: .update,
            cellChanges: [CellChange(columnIndex: 1, columnName: "name", oldValue: .null, newValue: "Ann")],
            originalRow: ["42", .null]
        )
        let text = ChangeReviewRowText(row(change), nullDisplay: "NULL")

        #expect(text.name.map { String($0.characters) } == "id = 42")
        #expect(text.detail.map { String($0.characters) } == "name = NULL → Ann")
        #expect(text.spoken.contains("Ann"))
        #expect(text.spoken.contains(String(localized: "No value (NULL)")))
        #expect(text.detail?.runs.contains { $0.inlinePresentationIntent == .emphasized } == true)
    }

    @Test("A line lists three changed columns and counts the rest")
    func updateLineCountsTheRest() {
        let columns = ["id", "a", "b", "c", "d", "e"]
        let change = RowChange(
            rowID: .existing(0),
            type: .update,
            cellChanges: (1 ... 5).map {
                CellChange(columnIndex: $0, columnName: columns[$0], oldValue: "0", newValue: "1")
            },
            originalRow: ["42", "0", "0", "0", "0", "0"]
        )
        let detail = ChangeReviewRowText(row(change, columns: columns), nullDisplay: "NULL").detail

        #expect(
            detail.map { String($0.characters) }
                == "a = 0 → 1, b = 0 → 1, c = 0 → 1, " + String(format: String(localized: "%lld more"), Int64(2))
        )
    }

    @Test("A new row left to its defaults has no name to show")
    func newRowWithoutValues() {
        let change = RowChange(rowID: .inserted(UUID()), type: .insert, expressionColumns: [0, 1])
        let text = ChangeReviewRowText(row(change, inserted: [.columnDefault, .columnDefault]), nullDisplay: "NULL")

        #expect(text.name == nil)
        #expect(text.detail == nil)
        #expect(text.spoken == RowWriteKind.insert.reviewLabel)
    }
}
