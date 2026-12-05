import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct ResultsJsonViewTests {
    private func makeTableRows() -> TableRows {
        let rows: ContiguousArray<Row> = [
            Row(id: .existing(0), values: [.text("active"), .text("a")]),
            Row(id: .existing(1), values: [.text("inactive"), .text("b")]),
            Row(id: .existing(2), values: [.text("active"), .text("c")]),
            Row(id: .existing(3), values: [.null, .text("d")]),
        ]
        return TableRows(
            rows: rows,
            columns: ["status", "name"],
            columnTypes: [.text(rawType: nil), .text(rawType: nil)]
        )
    }

    private func compute(
        displayIDs: [RowID]? = nil,
        selectedIndices: Set<Int>,
        deletedRowIDs: Set<RowID> = [],
        columnLayout: ColumnLayoutState = ColumnLayoutState()
    ) -> ResultsJsonView.RenderedJson {
        ResultsJsonView.computeJson(
            tableRows: makeTableRows(),
            displayIDs: displayIDs,
            selectedIndices: selectedIndices,
            deletedRowIDs: deletedRowIDs,
            columnLayout: columnLayout
        )
    }

    @Test("no selection renders every row")
    func noSelectionRendersEveryRow() {
        let result = compute(selectedIndices: [])

        #expect(result.resolvedCount == 4)
        #expect(result.json.contains("\"a\""))
        #expect(result.json.contains("\"d\""))
    }

    @Test("no selection follows the displayed order, not the fetch order")
    func noSelectionFollowsDisplayOrder() {
        let result = compute(displayIDs: [.existing(2), .existing(0)], selectedIndices: [])

        #expect(result.resolvedCount == 2)
        let first = result.json.range(of: "\"c\"")
        let second = result.json.range(of: "\"a\"")
        #expect(first != nil)
        #expect(second != nil)
        if let first, let second {
            #expect(first.lowerBound < second.lowerBound)
        }
    }

    @Test("no selection excludes rows a value filter removed")
    func noSelectionExcludesFilteredRows() {
        let result = compute(displayIDs: [.existing(0), .existing(2)], selectedIndices: [])

        #expect(result.resolvedCount == 2)
        #expect(!result.json.contains("\"b\""))
        #expect(!result.json.contains("\"d\""))
    }

    @Test("a row marked for deletion is left out of the document")
    func pendingDeletionIsExcluded() {
        let result = compute(selectedIndices: [], deletedRowIDs: [.existing(1)])

        #expect(result.resolvedCount == 3)
        #expect(!result.json.contains("\"b\""))
        #expect(result.json.contains("\"a\""))
        #expect(result.json.contains("\"d\""))
    }

    @Test("a row marked for deletion is left out even when it is part of the selection")
    func pendingDeletionIsExcludedFromASelection() {
        let result = compute(selectedIndices: [0, 1], deletedRowIDs: [.existing(1)])

        #expect(result.resolvedCount == 1)
        #expect(result.json.contains("\"a\""))
        #expect(!result.json.contains("\"b\""))
    }

    @Test("a deletion stays on its row whatever position the display order gives it")
    func pendingDeletionFollowsItsRow() {
        let result = compute(
            displayIDs: [.existing(2), .existing(0)], selectedIndices: [], deletedRowIDs: [.existing(2)]
        )

        #expect(result.resolvedCount == 1)
        #expect(result.json.contains("\"a\""))
        #expect(!result.json.contains("\"c\""))
    }

    @Test("a hidden column is left out")
    func hiddenColumnIsExcluded() {
        var layout = ColumnLayoutState()
        layout.hiddenColumns = ["status"]

        let result = compute(selectedIndices: [], columnLayout: layout)

        #expect(!result.json.contains("status"))
        #expect(result.json.contains("name"))
    }

    @Test("columns follow the order the user arranged")
    func columnsFollowUserOrder() {
        var layout = ColumnLayoutState()
        layout.columnOrder = ["name", "status"]

        let result = compute(selectedIndices: [], columnLayout: layout)

        let name = result.json.range(of: "name")
        let status = result.json.range(of: "status")
        #expect(name != nil)
        #expect(status != nil)
        if let name, let status {
            #expect(name.lowerBound < status.lowerBound)
        }
    }

    @Test("A cell a pending edit set to the default renders as null, and stored text that reads DEFAULT stays text")
    func pendingDefaultRendersAsNull() {
        let inserted = RowID.inserted(UUID())
        let tableRows = TableRows(
            rows: [
                Row(id: .existing(0), values: [.text("DEFAULT"), .text("a")]),
                Row(id: inserted, values: [.columnDefault, .text("b")]),
            ],
            columns: ["status", "name"],
            columnTypes: [.text(rawType: nil), .text(rawType: nil)]
        )

        let result = ResultsJsonView.computeJson(
            tableRows: tableRows,
            displayIDs: nil,
            selectedIndices: [],
            defaultedCells: [inserted: [0]],
            columnLayout: ColumnLayoutState()
        )

        #expect(result.json.contains("\"status\": \"DEFAULT\""))
        #expect(result.json.contains("\"status\": null"))
    }

    @Test("an empty result renders an empty array")
    func emptyResultRendersEmptyArray() {
        let result = ResultsJsonView.computeJson(
            tableRows: TableRows(),
            displayIDs: nil,
            selectedIndices: [],
            columnLayout: ColumnLayoutState()
        )

        #expect(result.resolvedCount == 0)
        #expect(result.json == "[]")
    }

    @Test("wide integers stay exact in JSON text and tree output")
    func wideIntegersStayExact() throws {
        let value = "340282366920938463463374607431768211455"
        let tableRows = TableRows(
            rows: [Row(id: .existing(0), values: [.text(value)])],
            columns: ["value"],
            columnTypes: [.integer(rawType: "UINT128")]
        )

        let result = ResultsJsonView.computeJson(
            tableRows: tableRows,
            displayIDs: nil,
            selectedIndices: [],
            columnLayout: ColumnLayoutState()
        )

        #expect(result.json.contains("\"value\": \(value)"))
        let reindented = try #require(result.json.prettyPrintedAsJson())
        #expect(result.pretty == reindented)
        #expect(reindented.contains(value))
        guard case .success(let root) = result.parseResult else {
            if case .failure(let error) = result.parseResult {
                Issue.record("expected valid JSON tree, got \(error)")
            }
            return
        }
        guard let numberNode = root.children.first?.children.first else {
            Issue.record("expected the wide integer node")
            return
        }
        if case .number = numberNode.valueType {} else {
            Issue.record("expected a JSON number node")
        }
        #expect(numberNode.rawValue == value)
        #expect(numberNode.displayValue == value)
    }

    @Test("the tree size cap counts the document, not the indentation of the rendered text")
    func treeSizeCapCountsTheCompactDocument() {
        let rows = ContiguousArray((0..<2_000).map { index in
            Row(id: .existing(index), values: [.text("active"), .text("name-\(1_000 + index)")])
        })
        let tableRows = TableRows(
            rows: rows,
            columns: ["status", "name"],
            columnTypes: [.text(rawType: nil), .text(rawType: nil)]
        )

        let result = ResultsJsonView.computeJson(
            tableRows: tableRows,
            displayIDs: nil,
            selectedIndices: [],
            columnLayout: ColumnLayoutState()
        )

        #expect((result.json as NSString).length > 100_000)
        #expect((JsonReindenter.normalize(result.json) as NSString).length < 100_000)
        guard case .success(let root) = result.parseResult else {
            Issue.record("expected a tree for a result under the cap in compact form")
            return
        }
        #expect(root.children.first?.children.last?.rawValue == "name-1000")
    }

    @Test("a selection narrows the output to the selected rows")
    func selectionNarrowsTheOutput() {
        let result = compute(selectedIndices: [1])

        #expect(result.resolvedCount == 1)
        #expect(result.json.contains("\"b\""))
        #expect(!result.json.contains("\"a\""))
    }

    @Test("a selection resolves through the display order, not the raw row order")
    func selectionResolvesThroughDisplayOrder() {
        let result = compute(displayIDs: [.existing(0), .existing(2)], selectedIndices: [1])

        #expect(result.resolvedCount == 1)
        #expect(result.json.contains("\"c\""))
        #expect(!result.json.contains("\"b\""))
    }

    @Test("a display index past the filtered set is skipped instead of subscripting the rows")
    func outOfRangeDisplayIndexIsSkipped() {
        let result = compute(displayIDs: [.existing(0), .existing(2)], selectedIndices: [1, 7])

        #expect(result.resolvedCount == 1)
        #expect(result.json.contains("\"c\""))
    }

    @Test("a selection that resolves to nothing reports zero rows rather than a full result set")
    func selectionResolvingToNothingReportsZero() {
        let result = compute(selectedIndices: [9, 10])

        #expect(result.resolvedCount == 0)
        #expect(result.json == "[]")
    }

    @Test("selected rows are emitted in display order regardless of selection order")
    func selectedRowsKeepDisplayOrder() {
        let result = compute(selectedIndices: [2, 0])

        #expect(result.resolvedCount == 2)
        let first = result.json.range(of: "\"a\"")
        let second = result.json.range(of: "\"c\"")
        #expect(first != nil)
        #expect(second != nil)
        if let first, let second {
            #expect(first.lowerBound < second.lowerBound)
        }
    }

    @Test("With no JSON column the serializer's text is already indented and is shown as it is")
    func noJsonColumnSkipsTheReindent() {
        let result = compute(selectedIndices: [])

        #expect(result.pretty == result.json)
        #expect(result.pretty == JsonReindenter.reindent(result.json))
    }

    @Test("A JSON column's value is still indented in the text view")
    func jsonColumnIsIndented() {
        let tableRows = TableRows(
            rows: [Row(id: .existing(0), values: [.text("a"), .text(#"{"k":[1,2]}"#)])],
            columns: ["name", "meta"],
            columnTypes: [.text(rawType: nil), .json(rawType: "jsonb")]
        )

        let result = ResultsJsonView.computeJson(
            tableRows: tableRows,
            displayIDs: nil,
            selectedIndices: [],
            columnLayout: ColumnLayoutState()
        )

        #expect(result.json.contains(#""meta": {"k":[1,2]}"#))
        #expect(result.pretty == JsonReindenter.reindent(result.json))
        #expect(result.pretty.contains("\"meta\": {\n      \"k\": [\n        1,"))
    }

    @Test("With every column hidden each row shows as an empty object")
    func everyColumnHiddenShowsEmptyObjects() {
        var layout = ColumnLayoutState()
        layout.hiddenColumns = ["status", "name"]

        let result = compute(selectedIndices: [0, 1], columnLayout: layout)

        #expect(result.pretty == "[\n  {},\n  {}\n]")
    }

    @Test("A result past the document's row cap counts only the rows the document holds")
    func countsTheRowsTheDocumentHolds() {
        let rows = ContiguousArray((0..<50_001).map { Row(id: .existing($0), values: [.text("r\($0)")]) })
        let tableRows = TableRows(rows: rows, columns: ["name"], columnTypes: [.text(rawType: nil)])

        let result = ResultsJsonView.computeJson(
            tableRows: tableRows,
            displayIDs: nil,
            selectedIndices: [],
            columnLayout: ColumnLayoutState()
        )

        #expect(result.resolvedCount == 50_000)
        #expect(!result.json.contains("\"r50000\""))
    }

    @Test("A render whose task is cancelled returns early with nothing to show")
    func cancelledRenderReturnsEarly() async {
        let tableRows = makeTableRows()
        let task = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return await ResultsJsonView.render(
                tableRows: tableRows,
                displayIDs: nil,
                selectedRowRuns: RowIDRuns(),
                deletedRowIDs: [],
                defaultedCells: [:],
                columnLayout: ColumnLayoutState()
            )
        }

        let result = await task.value

        #expect(result.json.isEmpty)
        #expect(result.resolvedCount == 0)
    }
}
