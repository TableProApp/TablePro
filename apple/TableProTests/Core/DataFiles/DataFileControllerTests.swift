//
//  DataFileControllerTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTabular
import TableProTabularIO
import Testing

@MainActor
enum DataFileFixture {
    static func open(data: Data, fileExtension: String, undoManager: UndoManager) async throws -> (DataFileController, URL) {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("DataFileControllerTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let url = directory.appendingPathComponent("people.\(fileExtension)")
        try data.write(to: url)
        let controller = DataFileController()
        controller.undoManager = undoManager
        let kind = try #require(DataFileKind.classify(url))
        controller.load(url: url, kind: kind)
        await controller.waitForPendingWork()
        #expect(controller.loadState == .loaded)
        return (controller, url)
    }

    // The grid as the window builds it, with the window's configuration.
    static func grid(for controller: DataFileController) -> DataGridViewController {
        controller.gridModel.configuration = DataFileContentView.gridConfiguration(for: controller)
        return DataGridViewController(model: controller.gridModel)
    }

    static func item(_ title: String, in menu: NSMenu?) -> NSMenuItem? {
        menu?.items.first { $0.title == title }
    }

    static func perform(_ item: NSMenuItem) {
        guard let action = item.action else { return }
        _ = NSApp.sendAction(action, to: item.target, from: item)
    }
}

// Header geometry exists only once the grid is laid out in a window.
@MainActor
private final class MountedDataFileGrid {
    let grid: DataGridViewController
    let window: NSWindow

    init(controller: DataFileController) {
        grid = DataFileFixture.grid(for: controller)
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 600, height: 240),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = grid.view
        grid.view.layoutSubtreeIfNeeded()
    }

    func tearDown() {
        grid.dismantle()
        window.contentView = nil
    }
}

@MainActor
struct DataFileControllerTests {
    private let undoManager = UndoManager()

    private func loaded(_ text: String, fileExtension: String = "csv") async throws -> (DataFileController, URL) {
        try await loaded(data: Data(text.utf8), fileExtension: fileExtension)
    }

    private func loaded(data: Data, fileExtension: String) async throws -> (DataFileController, URL) {
        try await DataFileFixture.open(data: data, fileExtension: fileExtension, undoManager: undoManager)
    }

    private func loaded(workbook base64: String) async throws -> DataFileController {
        let data = try #require(Data(base64Encoded: base64))
        let (controller, _) = try await loaded(data: data, fileExtension: "xlsx")
        return controller
    }

    // A cell range on the page, as the grid's selection holds it.
    private func select(_ cells: [(row: Int, column: Int)], in controller: DataFileController) {
        let rects = cells.map { GridRect(rows: $0.row...$0.row, columns: $0.column...$0.column) }
        let active = cells.last.map { GridCoord(row: $0.row, displayColumn: $0.column) }
        controller.gridModel.setSelection(GridSelection(rectangles: rects, activeCell: active, anchor: active))
    }

    private func editableGrid(_ controller: DataFileController) -> DataGridModel {
        let model = controller.gridModel
        model.configuration.isEditable = true
        return model
    }

    private func column(_ controller: DataFileController, _ index: Int) -> [String] {
        (0..<controller.tableRows.count).map { position in
            let row = controller.tableRows.materializedRow(at: position)!
            guard case .text(let text) = row.values[index] else { return "" }
            return text
        }
    }

    @Test("Opening a CSV shows its header and rows")
    func opensCSV() async throws {
        let (controller, _) = try await loaded("name,age\nAlice,30\nBob,41\n")
        #expect(controller.columnNames.displayNames == ["name", "age"])
        #expect(column(controller, 0) == ["Alice", "Bob"])
        #expect(controller.inferredKinds[controller.columnNames.ids[1]] == .integer)
    }

    @Test("Duplicate and empty headers get unique display names")
    func uniqueDisplayNames() async throws {
        let (controller, _) = try await loaded("amount,amount,,name\n1,2,3,x\n")
        #expect(controller.columnNames.displayNames == ["amount", "amount (2)", "Column 3", "name"])
    }

    @Test("An edit under a filter lands on the row the user sees")
    func editUnderFilterTargetsTheVisibleRow() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\nC,Paris\n")
        controller.filterState.filters = [TableFilter(columnName: "city", filterOperator: .equal, value: "London")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()
        #expect(column(controller, 0) == ["B"])
        controller.setCell(pageRow: 0, column: 1, text: "Rome")
        let table = try #require(controller.table)
        #expect(table.cells(row: 0).map(\.text) == ["A", "Paris"])
        #expect(table.cells(row: 1).map(\.text) == ["B", "Rome"])
        #expect(column(controller, 1) == ["Rome"])
    }

    @Test("A column the file lacks refuses the apply instead of showing every row as filtered")
    func unrunnableRowRefusesApply() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\n")
        controller.filterState.filters = [
            TableFilter(columnName: "city", value: "London"),
            TableFilter(columnName: "country", value: "VN"),
        ]

        controller.applyCheckedFilters()
        await controller.waitForPendingWork()

        #expect(controller.filterState.applied == nil)
        #expect(controller.statusMessage == String(localized: "This file cannot filter rows with these conditions."))
        #expect(column(controller, 0) == ["A", "B"])
    }

    @Test("A clause is not one of the file's conditions: the checked conditions run without it")
    func clauseStaysOutOfTheConditions() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\n")
        let london = TableFilter(columnName: "city", value: "London")
        controller.filterState.filters = [london, TableFilter.rawCondition("id > 5")]

        controller.applyCheckedFilters()
        await controller.waitForPendingWork()

        let ran = controller.filterState.applied?.filters.map(\.id)
        #expect(ran == [london.id])
        #expect(column(controller, 0) == ["B"])
    }

    // Compared as text, "9" sorts after "50" and would be kept too.
    @Test("A cell filter on a number column compares numbers, not text")
    func cellFilterComparesNumbersAsNumbers() async throws {
        let (controller, _) = try await loaded("amount,name\n9,nine\n50,fifty\n100,hundred\n")

        controller.addFilter(TableFilter(columnName: "amount", filterOperator: .greaterThan, value: "50"))
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["100"])
    }

    // A cell filter skipped the commit, so Escape went back past it and the bar dropped a condition still running.
    @Test("Escape after a cell filter keeps the condition it added")
    func cellFilterMovesTheRevertPoint() async throws {
        let (controller, _) = try await loaded("amount,name\n9,nine\n50,fifty\n100,hundred\n")
        var applied = controller.filterState
        applied.filters = [TableFilter(columnName: "amount", filterOperator: .greaterThan, value: "9")]
        controller.commitFilterState(applied.applyingCheckedRows())
        await controller.waitForPendingWork()

        controller.addFilter(TableFilter(columnName: "amount", filterOperator: .lessThan, value: "100"))
        await controller.waitForPendingWork()

        #expect(controller.filterState.revertingEdit() == nil)
        #expect(column(controller, 0) == ["50"])
    }

    @Test("Picking a value from the column statistics filters the file to its rows")
    func statisticsValueFiltersTheFile() async throws {
        let (controller, _) = try await loaded("city\nParis\nLondon\nParis\nRome\n")
        let city = try #require(controller.columnNames.ids.first)
        let request = try #require(controller.statisticsRequest(for: city))
        let summary = try await request.summarize { _ in }
        let paris = try #require(summary.topValues.first { $0.value == "Paris" })
        #expect(paris.count == 2)

        controller.addEqualsFilter(column: city, value: paris)
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["Paris", "Paris"])
    }

    @Test("Deleting a row under a sort removes that row and keeps the order")
    func deleteUnderSortTargetsTheVisibleRow() async throws {
        let (controller, _) = try await loaded("n\n3\n1\n2\n")
        controller.updateSort(SortState(columns: [SortColumn(columnIndex: 0, direction: .ascending)]))
        await controller.waitForPendingWork()
        #expect(column(controller, 0) == ["1", "2", "3"])
        _ = controller.deleteRows(pageRows: [1])
        #expect(column(controller, 0) == ["1", "3"])
        #expect(controller.table?.rowCount == 2)
    }

    @Test("Undo restores an edit and redo applies it again")
    func undoAndRedo() async throws {
        let (controller, _) = try await loaded("a\nx\n")
        controller.setCell(pageRow: 0, column: 0, text: "y")
        #expect(column(controller, 0) == ["y"])
        controller.undoManager?.undo()
        #expect(column(controller, 0) == ["x"])
        controller.undoManager?.redo()
        #expect(column(controller, 0) == ["y"])
    }

    @Test("Set Cells to Value writes the cells the grid selected, not the focused column")
    func setCellsToValueWritesTheGridCells() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\nC,Rome\n")
        select([(row: 0, column: 1), (row: 2, column: 1)], in: controller)
        let target = try #require(controller.cellTarget())
        #expect(target.cells.map { $0.column } == [controller.columnNames.ids[1]])
        #expect(!target.coversWholeColumns)

        controller.applyCleanup(.setValue("Oslo"), target: target, actionName: "Set Cells to Value")
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["A", "B", "C"])
        #expect(column(controller, 1) == ["Oslo", "London", "Oslo"])
    }

    @Test("Cell edits made as one batch are one commit and one undo step")
    func batchedCellEditsAreOneUndoStep() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\nC,Rome\n")

        controller.batchCellEdits(actionName: "Paste Cells") {
            controller.setCell(pageRow: 0, column: 1, text: "Oslo")
            controller.setCell(pageRow: 2, column: 1, text: "Oslo")
        }

        #expect(column(controller, 1) == ["Oslo", "London", "Oslo"])
        #expect(undoManager.undoActionName == "Paste Cells")
        undoManager.undo()
        #expect(column(controller, 1) == ["Paris", "London", "Rome"])
    }

    @Test("A grid command over several cells is one commit and one undo step")
    func gridCommitIsOneUndoStep() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\nC,Rome\n")
        let model = editableGrid(controller)
        let city = try #require(model.columns.column(at: 1))
        let first = try #require(model.rowID(at: 0))
        let third = try #require(model.rowID(at: 2))
        let rowIDs = [first, third]
        let edits = rowIDs.map { DataGridCellEdit(rowID: $0, columnID: city.id, value: .enteredText("Oslo")) }

        #expect(model.commit(edits, actionName: "Set Value"))

        #expect(column(controller, 1) == ["Oslo", "London", "Oslo"])
        #expect(undoManager.undoActionName == "Set Value")
        undoManager.undo()
        #expect(column(controller, 1) == ["Paris", "London", "Rome"])
    }

    @Test("A grid edit under a sort lands on the row it was made on")
    func gridEditUnderSortTargetsItsRow() async throws {
        let (controller, _) = try await loaded("n,tag\n3,c\n1,a\n2,b\n")
        controller.updateSort(SortState(columns: [SortColumn(columnIndex: 0, direction: .ascending)]))
        await controller.waitForPendingWork()
        #expect(column(controller, 0) == ["1", "2", "3"])
        let model = editableGrid(controller)
        let rowID = try #require(model.rowID(at: 2))
        let tag = try #require(model.columns.column(at: 1))

        #expect(model.commit([DataGridCellEdit(rowID: rowID, columnID: tag.id, value: .enteredText("z"))], actionName: "Edit Cell"))

        #expect(controller.table?.cells(row: 0).map(\.text) == ["3", "z"])
        #expect(column(controller, 1) == ["a", "b", "z"])
    }

    @Test("A read-only file takes no commit from the grid")
    func readOnlyFileRefusesGridCommits() async throws {
        let controller = try await loaded(workbook: Self.twoSheetWorkbook)
        let model = controller.gridModel
        model.configuration.isEditable = true
        let name = try #require(model.columns.column(at: 0))
        let rowID = try #require(model.rowID(at: 0))

        #expect(!model.commit([DataGridCellEdit(rowID: rowID, columnID: name.id, value: .enteredText("x"))], actionName: "Edit Cell"))
        #expect(column(controller, 0) == ["Ann", "Bob", "Cy"])
    }

    @Test("Separate cells in two columns change only those cells, not the rows and columns between them")
    func separateCellsStaySeparate() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\n")
        select([(row: 0, column: 0), (row: 1, column: 1)], in: controller)
        let target = try #require(controller.cellTarget())
        #expect(!target.coversWholeColumns)

        controller.applyCleanup(.setValue("x"), target: target, actionName: "Set Cells to Value")
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["x", "B"])
        #expect(column(controller, 1) == ["Paris", "x"])
    }

    // A click selects the whole row; a cleanup command still changes only the cell under the cursor.
    @Test("A clicked cell is the one a cleanup command changes")
    func clickedCellIsTheTarget() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\n")
        controller.gridModel.selectCell(GridCoord(row: 1, displayColumn: 1))
        let target = try #require(controller.cellTarget())

        controller.applyCleanup(.setValue("x"), target: target, actionName: "Set Cells to Value")
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["A", "B"])
        #expect(column(controller, 1) == ["Paris", "x"])
    }

    @Test("Changing the query goes back to the first page")
    func queryChangeResetsPage() async throws {
        let rows = (1...30).map { "row\($0)" }.joined(separator: "\n")
        let (controller, _) = try await loaded("v\n" + rows + "\n")
        controller.pageSize = 10
        controller.goToPage(offsetBy: 2)
        #expect(controller.pageOffset == 20)
        controller.setQuickSearch("row1")
        controller.runQuery()
        await controller.waitForPendingWork()
        #expect(controller.pageOffset == 0)
    }

    @Test("Pasting rows wider than the table adds columns")
    func pasteWiderAddsColumns() async throws {
        let (controller, _) = try await loaded("a,b\n1,2\n")
        controller.pasteRows([["3", "4", "5"]])
        #expect(controller.columnNames.count == 3)
        #expect(controller.table?.cells(row: 1).map(\.text) == ["3", "4", "5"])
    }

    // The file's find searches every row off the main actor; the search has settled when this returns.
    private func find(_ term: String, in controller: DataFileController) async -> DataGridModel {
        let model = editableGrid(controller)
        controller.showFind(replacing: true)
        model.find.term = term
        model.findQueryDidChange()
        await model.findSearchSettled()
        return model
    }

    @Test("Replace All is one undo step")
    func replaceAllIsOneUndoStep() async throws {
        let (controller, _) = try await loaded("a\nfoo\nfoo bar\nbaz\n")
        let model = await find("foo", in: controller)
        model.find.replacement = "qux"

        model.replaceAllMatches()
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["qux", "qux bar", "baz"])
        #expect(undoManager.undoActionName == String(localized: "Replace All"))
        controller.undoManager?.undo()
        #expect(column(controller, 0) == ["foo", "foo bar", "baz"])
    }

    @Test("Undoing Replace All finds the restored matches again")
    func undoRefreshesFind() async throws {
        let (controller, _) = try await loaded("a\nfoo\nfoo bar\nbaz\n")
        let model = await find("foo", in: controller)
        #expect(model.find.isVisible)
        #expect(model.find.showsReplace)
        #expect(model.find.matches.count == 2)
        model.find.replacement = "qux"
        model.replaceAllMatches()
        await controller.waitForPendingWork()
        await model.findSearchSettled()
        #expect(model.find.matches.isEmpty)
        controller.undoManager?.undo()
        await controller.waitForPendingWork()
        await model.findSearchSettled()
        #expect(model.find.matches.count == 2)
    }

    @Test("A find match becomes the active cell on the matched column")
    func findMatchIsTheActiveCell() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,Oslo\n")
        let model = await find("oslo", in: controller)

        #expect(model.find.matches.count == 1)
        #expect(model.selection.activeCell == GridCoord(row: 1, displayColumn: 1))
        #expect(controller.activeCell()?.column == controller.columnNames.ids[1])
    }

    @Test("Replace in Column on a hidden column shows the column and replaces only in it")
    func replaceInHiddenColumnStaysInIt() async throws {
        let (controller, _) = try await loaded("name,notes\nfoo,foo\nbar,foo bar\n")
        let model = editableGrid(controller)
        controller.columnLayout.hiddenColumns.insert("notes")

        controller.scopeFind(to: controller.columnNames.ids[1])
        model.find.term = "foo"
        model.findQueryDidChange()
        await model.findSearchSettled()

        #expect(!controller.columnLayout.hiddenColumns.contains("notes"))
        let scope = try #require(model.find.options.columnScope)
        #expect(model.columns.column(id: scope)?.name == "notes")
        #expect(model.find.matches.count == 2)
        model.find.replacement = "qux"
        model.replaceAllMatches()
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["foo", "bar"])
        #expect(column(controller, 1) == ["qux", "qux bar"])
    }

    @Test("Show Row as JSON on a row outside the selection shows that row")
    func showRowAsJSONSelectsTheClickedRow() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\nC,Rome\n")
        let grid = DataFileFixture.grid(for: controller)
        controller.selectRows(pageRows: [0])

        let menu = grid.rowMenu(forRow: 2, displayColumn: 1, in: .main)
        DataFileFixture.perform(try #require(DataFileFixture.item(String(localized: "Show Row as JSON"), in: menu)))

        #expect(controller.isInspectorVisible)
        #expect(controller.selectedRowIndices == [2])
    }

    @Test("Insert Row Above and Below on a row inside the selection anchor at the row right-clicked")
    func insertRowItemsAnchorAtTheClickedRow() async throws {
        let (controller, _) = try await loaded("n\n1\n2\n3\n4\n")
        let grid = DataFileFixture.grid(for: controller)
        controller.selectRows(pageRows: [0, 1, 2])

        let menu = grid.rowMenu(forRow: 2, displayColumn: 0, in: .main)
        let above = try #require(DataFileFixture.item(String(localized: "Insert Row Above"), in: menu))
        let below = try #require(DataFileFixture.item(String(localized: "Insert Row Below"), in: menu))
        #expect(above.representedObject as? Int == 2)
        #expect(below.representedObject as? Int == 2)

        controller.insertRow(anchoredAtPageRow: below.representedObject as? Int, below: true)
        #expect(column(controller, 0) == ["1", "2", "3", "", "4"])
    }

    @Test("Column Statistics points at the column's header; a hidden column has no header to point at")
    func statisticsAnchorIsTheColumnHeader() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\n")
        let mounted = MountedDataFileGrid(controller: controller)
        defer { mounted.tearDown() }
        let ids = controller.columnNames.ids

        let name = try #require(controller.headerAnchor(for: ids[0]))
        let city = try #require(controller.headerAnchor(for: ids[1]))

        #expect(name.view is NSTableHeaderView)
        #expect(city.view === name.view)
        #expect(name.rect.width > 0)
        #expect(city.rect.minX >= name.rect.maxX - 1)

        controller.columnLayout.hiddenColumns.insert("city")
        #expect(controller.headerAnchor(for: ids[1])?.view == nil)
    }

    @Test("The header menu offers Display As on a file's column and applies the chosen format")
    func headerMenuOffersDisplayAs() async throws {
        let (controller, _) = try await loaded("payload\nabc\n")
        let grid = DataFileFixture.grid(for: controller)
        let column = try #require(controller.gridModel.columns.column(at: 0))

        let menu = grid.headerMenu(for: column)
        let displayAs = try #require(DataFileFixture.item(String(localized: "Display As"), in: menu)?.submenu)
        #expect(displayAs.items.contains { $0.title == ValueDisplayFormat.uuid.displayName })
        DataFileFixture.perform(try #require(displayAs.items.first { $0.title == ValueDisplayFormat.json.displayName }))

        #expect(controller.gridModel.store.displayFormats.first == .json)
    }

    @Test("Saving writes untouched rows byte for byte and the edited row once")
    func saveRoundTrip() async throws {
        let (controller, url) = try await loaded("id,name\r\n1,\"Doe, Jane\"\r\n2,x")
        controller.setCell(pageRow: 1, column: 1, text: "y")
        let output = url.deletingLastPathComponent().appendingPathComponent("out.csv")
        try controller.write(to: output, typeName: DataFileKind.commaSeparatedType)
        let written = try String(contentsOf: output, encoding: .utf8)
        #expect(written == "id,name\r\n1,\"Doe, Jane\"\r\n2,y")
    }

    @Test("Saving as TSV writes tabs")
    func saveAsTabSeparated() async throws {
        let (controller, url) = try await loaded("a,b\n1,\"x,y\"\n")
        let output = url.deletingLastPathComponent().appendingPathComponent("out.tsv")
        try controller.write(to: output, typeName: DataFileKind.tabSeparatedType)
        #expect(try String(contentsOf: output, encoding: .utf8) == "a\tb\n1\tx,y\n")
    }

    @Test("A TSV with commas in its values opens tab-delimited")
    func tsvOpensWithTabs() async throws {
        let (controller, _) = try await loaded("name\taddress\nAnn\t1 Main St, Apt 4\n", fileExtension: "tsv")
        #expect(controller.columnNames.displayNames == ["name", "address"])
        #expect(column(controller, 1) == ["1 Main St, Apt 4"])
    }

    @Test("Every filter operator maps to an engine comparison", arguments: FilterOperator.allCases)
    func everyOperatorMaps(_ filterOperator: FilterOperator) {
        #expect(DataFileFilterMapping.comparison(for: filterOperator).rawValue.isEmpty == false)
    }

    @Test("A CSV column is not nullable, so a NULL edit writes an empty value")
    func csvColumnIsNotNullable() async throws {
        let (controller, _) = try await loaded("a\nx\n")
        #expect(controller.tableRows.columnNullable["a"] == false)
        controller.setCell(pageRow: 0, column: 0, text: nil)
        #expect(controller.table?.cells(row: 0) == [.text("")])
    }

    @Test("CSV cells are never NULL")
    func nullSemantics() async throws {
        let (controller, _) = try await loaded("a\n\nNULL\n")
        controller.filterState.filters = [TableFilter(columnName: "a", filterOperator: .isNull)]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()
        #expect(controller.visibleRowCount == 0)
    }

    private func streamedRows(_ source: DataFileExportDataSource) async throws -> (PluginStreamHeader?, [[String]]) {
        var header: PluginStreamHeader?
        var rows: [[String]] = []
        for try await element in source.streamRows(table: "", databaseName: "") {
            switch element {
            case .header(let value):
                header = value
            case .rows(let batch):
                rows += batch.map { row in row.map { $0.asText ?? "NULL" } }
            }
        }
        return (header, rows)
    }

    @Test("Export offers filtered rows when a filter is on and streams them in display order")
    func exportFilteredRows() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\nC,Paris\n")
        controller.filterState.filters = [TableFilter(columnName: "city", filterOperator: .equal, value: "Paris")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()
        controller.updateSort(SortState(columns: [SortColumn(columnIndex: 0, direction: .descending)]))
        await controller.waitForPendingWork()
        let request = try #require(controller.exportRequest(title: "people.csv", suggestedFileName: "people"))
        #expect(request.scopes.map(\.id) == [DataFileExportScopeID.all, DataFileExportScopeID.filtered])
        #expect(request.initialScope?.id == DataFileExportScopeID.filtered)
        #expect(request.initialScope?.rowCount == 2)
        let source = try #require(request.initialScope?.makeDataSource() as? DataFileExportDataSource)
        let (header, rows) = try await streamedRows(source)
        #expect(header?.columns == ["name", "city"])
        #expect(rows == [["C", "Paris"], ["A", "Paris"]])
    }

    @Test("A file export uses the menu target without moving the selection")
    func exportMenuTarget() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\n")
        select([(0, 0)], in: controller)
        let key = try #require(controller.key(forPageRow: 1))
        let request = try #require(controller.exportRequest(title: "people", suggestedFileName: "people", selectedKeys: [key]))
        let scope = try #require(request.scope(withId: DataFileExportScopeID.selected))
        let source = try #require(scope.makeDataSource() as? DataFileExportDataSource)
        let (_, rows) = try await streamedRows(source)
        #expect(rows == [["B", "London"]])
        let selected = try #require(controller.key(forPageRow: 0))
        #expect(controller.selectedRowKeys() == [selected])
        let empty = controller.exportRequest(title: "people", suggestedFileName: "people", selectedKeys: [])
        #expect(empty?.scope(withId: DataFileExportScopeID.selected) == nil)
    }

    @Test("Export of all rows includes unsaved edits and spans batches")
    func exportAllRowsAcrossBatches() async throws {
        let count = DataFileExportDataSource.batchSize + 5
        let body = (0..<count).map { "\($0)" }.joined(separator: "\n")
        let (controller, _) = try await loaded("n\n" + body + "\n")
        controller.setCell(pageRow: 0, column: 0, text: "edited")
        let request = try #require(controller.exportRequest(title: "n.csv", suggestedFileName: "n"))
        let source = try #require(request.scope(withId: DataFileExportScopeID.all)?.makeDataSource() as? DataFileExportDataSource)
        let (_, rows) = try await streamedRows(source)
        #expect(rows.count == count)
        #expect(rows.first == ["edited"])
        #expect(rows.last == ["\(count - 1)"])
    }

    @Test("The import snapshot is UTF-8 CSV with the display header and unsaved edits")
    func importSnapshotWritesCSV() async throws {
        let (controller, _) = try await loaded("amount;amount\n1;\"x;y\"\n", fileExtension: "csv")
        controller.setCell(pageRow: 0, column: 0, text: "2")
        let table = try #require(controller.table)
        let snapshot = try await DataFileController.writeImportSnapshot(
            table: table,
            columns: controller.columnNames.ids,
            names: controller.columnNames.displayNames,
            format: .csv,
            progress: { _ in }
        )
        defer { try? FileManager.default.removeItem(at: snapshot.url) }
        #expect(snapshot.formatId == "csv")
        #expect(try String(contentsOf: snapshot.url, encoding: .utf8) == "amount,amount (2)\n2,x;y\n")
    }

    private static let twoSheetWorkbook = [
        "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"
    ].joined()

    @Test("A workbook opens read-only on its first sheet and reads another sheet when chosen")
    func workbookSheets() async throws {
        let controller = try await loaded(workbook: Self.twoSheetWorkbook)
        #expect(controller.sheets.map(\.name) == ["People", "Cities"])
        #expect(!controller.isEditable)
        #expect(controller.columnNames.displayNames == ["name", "age"])
        #expect(column(controller, 0) == ["Ann", "Bob", "Cy"])
        #expect(controller.sheets[1].table == nil)
        controller.selectSheet(1)
        await controller.waitForPendingWork()
        #expect(controller.loadState == .loaded)
        #expect(controller.columnNames.displayNames == ["city"])
        #expect(controller.totalRowCount == 5)
        controller.selectSheet(0)
        #expect(column(controller, 0) == ["Ann", "Bob", "Cy"])
    }

    @Test("A workbook sheet saves as CSV")
    func workbookSavesAsCSV() async throws {
        let data = try #require(Data(base64Encoded: Self.twoSheetWorkbook))
        let (controller, url) = try await loaded(data: data, fileExtension: "xlsx")
        let output = url.deletingLastPathComponent().appendingPathComponent("people.csv")
        try controller.write(to: output, typeName: DataFileKind.commaSeparatedType)
        #expect(try String(contentsOf: output, encoding: .utf8) == "name,age\nAnn,31\nBob,42\nCy,27\n")
    }

    @Test("A JSON Lines file opens with its keys as columns and null as NULL")
    func opensJSONLines() async throws {
        let (controller, _) = try await loaded("{\"id\":1,\"name\":null}\n{\"id\":2,\"city\":\"Hue\"}\n", fileExtension: "jsonl")
        #expect(controller.columnNames.displayNames == ["id", "name", "city"])
        #expect(controller.tableRows.value(at: 0, column: 1) == .null)
        #expect(controller.tableRows.columnNullable["name"] == true)
        #expect(controller.isEditable)
    }

    @Test("Saving a JSON Lines file rewrites only the edited member and keeps its type")
    func jsonEditKeepsType() async throws {
        let text = "{\"id\": 1, \"name\": \"Ann\"}\n{\"id\": 2, \"name\": \"Bob\"}\n"
        let (controller, url) = try await loaded(text, fileExtension: "jsonl")
        controller.setCell(pageRow: 1, column: 0, text: "20")
        let output = url.deletingLastPathComponent().appendingPathComponent("out.jsonl")
        try controller.write(to: output, typeName: DataFileKind.jsonLinesType)
        let written = try String(contentsOf: output, encoding: .utf8)
        #expect(written == "{\"id\": 1, \"name\": \"Ann\"}\n{\"id\": 20, \"name\": \"Bob\"}\n")
    }

    @Test("NULL and a number typed into a missing cell are written as JSON null and a number")
    func jsonNullAndTypedMissingCell() async throws {
        let (controller, url) = try await loaded("{\"n\":1,\"s\":\"a\"}\n{\"s\":\"b\"}\n", fileExtension: "jsonl")
        controller.setCell(pageRow: 0, column: 1, text: nil)
        controller.setCell(pageRow: 1, column: 0, text: "7")
        let output = url.deletingLastPathComponent().appendingPathComponent("out.jsonl")
        try controller.write(to: output, typeName: DataFileKind.jsonLinesType)
        let objects = try String(contentsOf: output, encoding: .utf8).split(separator: "\n").map { line in
            try JSONSerialization.jsonObject(with: Data(line.utf8)) as? NSDictionary
        }
        #expect(objects[0] == ["n": 1, "s": NSNull()])
        #expect(objects[1] == ["s": "b", "n": 7])
    }

    @Test("Renaming a column renames the key in every object")
    func jsonRenameColumn() async throws {
        let (controller, url) = try await loaded("[{\"a\":1},{\"a\":2}]", fileExtension: "json")
        controller.renameColumn(controller.columnNames.ids[0], to: "b")
        let output = url.deletingLastPathComponent().appendingPathComponent("out.json")
        try controller.write(to: output, typeName: DataFileKind.jsonType)
        #expect(try String(contentsOf: output, encoding: .utf8) == "[{\"b\":1},{\"b\":2}]")
    }

    @Test("A JSON array saves as JSON Lines")
    func jsonArraySavesAsLines() async throws {
        let (controller, url) = try await loaded("[{\"a\":1,\"b\":\"x\"}]", fileExtension: "json")
        let output = url.deletingLastPathComponent().appendingPathComponent("out.jsonl")
        try controller.write(to: output, typeName: DataFileKind.jsonLinesType)
        let line = try String(contentsOf: output, encoding: .utf8).trimmingCharacters(in: .newlines)
        #expect(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? NSDictionary == ["a": 1, "b": "x"])
    }

    @Test("A malformed JSON file names the row it failed on")
    func malformedJSONNamesTheRow() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("DataFileControllerTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let url = directory.appendingPathComponent("bad.jsonl")
        try Data("{\"a\":1}\n{\"a\":}\n".utf8).write(to: url)
        let controller = DataFileController()
        controller.load(url: url, kind: try #require(DataFileKind.classify(url)))
        await controller.waitForPendingWork()
        guard case .failed(let message) = controller.loadState else {
            Issue.record("Expected the load to fail")
            return
        }
        #expect(message.hasPrefix("Row 2 is not valid JSON"))
    }

    @Test("The import snapshot of a JSON file is JSON Lines with its nulls and numbers")
    func jsonImportSnapshot() async throws {
        let (controller, _) = try await loaded("{\"id\":1,\"note\":null}\n", fileExtension: "jsonl")
        #expect(controller.importFormat == .jsonLines)
        let table = try #require(controller.table)
        let snapshot = try await DataFileController.writeImportSnapshot(
            table: table,
            columns: controller.columnNames.ids,
            names: controller.columnNames.displayNames,
            format: controller.importFormat,
            progress: { _ in }
        )
        defer { try? FileManager.default.removeItem(at: snapshot.url) }
        #expect(snapshot.formatId == "json")
        let line = try String(contentsOf: snapshot.url, encoding: .utf8).trimmingCharacters(in: .newlines)
        #expect(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? NSDictionary == ["id": 1, "note": NSNull()])
    }

    @Test("A typed value picks its JSON kind from the cell it replaces or the column")
    func jsonKindRules() {
        #expect(DataFileController.jsonKind(for: "5", replacing: .missing, columnKind: .integer) == .number)
        #expect(DataFileController.jsonKind(for: "five", replacing: .missing, columnKind: .integer) == .text)
        #expect(DataFileController.jsonKind(for: "true", replacing: .null, columnKind: .boolean) == .boolean)
        #expect(DataFileController.jsonKind(for: "null", replacing: .missing, columnKind: .text) == .null)
        #expect(DataFileController.jsonKind(for: "{\"a\":1}", replacing: .object, columnKind: .text) == .object)
        #expect(DataFileController.jsonKind(for: "{broken", replacing: .object, columnKind: .text) == .text)
        #expect(DataFileController.jsonKind(for: "7", replacing: .text, columnKind: .integer) == .text)
    }

    @Test("Count messages use the singular for one")
    func countMessagesAgreeInNumber() {
        #expect(GridFindEngine.replacementMessage(replacements: 1, cells: 1) == "Replaced 1 match in 1 cell.")
        #expect(GridFindEngine.replacementMessage(replacements: 12, cells: 3) == "Replaced 12 matches in 3 cells.")
        #expect(DataFileController.duplicatesMessage(removed: 1) == "Removed 1 duplicate row.")
        #expect(DataFileController.changedCellsMessage(2) == "Changed 2 cells.")
        #expect(DataFileCountPhrase.raggedRows(1) == "1 row has a different number of fields")
    }

    @Test("A sort stays on its column when a column is inserted before it")
    func sortFollowsItsColumn() async throws {
        let (controller, _) = try await loaded("a,b\nx,3\ny,1\nz,2\n")
        controller.updateSort(SortState(columns: [SortColumn(columnIndex: 1, direction: .ascending)]))
        await controller.waitForPendingWork()
        #expect(column(controller, 1) == ["1", "2", "3"])
        controller.insertColumn(named: "new", at: 0)
        #expect(controller.sortState.columns.map(\.columnIndex) == [2])
        controller.runQuery()
        await controller.waitForPendingWork()
        #expect(column(controller, 2) == ["1", "2", "3"])
    }

    @Test("Undoing a rename puts the filter back on the old name")
    func undoRenameRestoresFilter() async throws {
        let (controller, _) = try await loaded("amount\n5\n50\n")
        controller.filterState.filters = [TableFilter(columnName: "amount", filterOperator: .greaterThan, value: "10")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()
        controller.renameColumn(controller.columnNames.ids[0], to: "total")
        #expect(controller.filterState.filters.map(\.columnName) == ["total"])
        controller.undoManager?.undo()
        await controller.waitForPendingWork()
        #expect(controller.columnNames.displayNames == ["amount"])
        #expect(controller.filterState.filters.map(\.columnName) == ["amount"])
        #expect(controller.visibleRowCount == 1)
    }

    @Test("A sort after renaming a filtered column keeps filtering by it")
    func sortAfterRenameKeepsFilter() async throws {
        let (controller, _) = try await loaded("amount\n5\n50\n70\n")
        controller.filterState.filters = [TableFilter(columnName: "amount", filterOperator: .greaterThan, value: "10")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()

        controller.renameColumn(controller.columnNames.ids[0], to: "total")
        controller.updateSort(SortState(columns: [SortColumn(columnIndex: 0, direction: .descending)]))
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["70", "50"])
    }

    @Test("Deleting a column a running filter reads reruns, even after its row was edited away from it")
    func deleteColumnOfRunningFilterReruns() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\n")
        controller.filterState.filters = [TableFilter(columnName: "city", value: "London")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()
        #expect(column(controller, 0) == ["B"])

        controller.filterState.filters[0] = controller.filterState.filters[0].selectingColumn("name")
        controller.deleteColumns([controller.columnNames.ids[1]])
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["A", "B"])
        controller.undoManager?.undo()
        await controller.waitForPendingWork()
        #expect(column(controller, 0) == ["B"])
    }

    @Test("Filters follow their column through a header toggle")
    func headerToggleCarriesFilters() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris\nB,London\n")
        controller.filterState.filters = [TableFilter(columnName: "city", value: "London")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()

        controller.setUsesFirstRowAsHeader(false)
        await controller.waitForPendingWork()

        #expect(controller.filterState.filters.map(\.columnName) == ["Column 2"])
        #expect(controller.filterState.applied?.filters.map(\.columnName) == ["Column 2"])
        #expect(column(controller, 0) == ["B"])
    }

    @Test("Deleting a column keeps filters, hidden columns and Display As on their own columns")
    func deleteKeepsColumnStateOnItsColumn() async throws {
        let (controller, _) = try await loaded("name,name,city\nA,x,Paris\nB,y,London\n")
        #expect(controller.columnNames.displayNames == ["name", "name (2)", "city"])
        controller.filterState.filters = [TableFilter(columnName: "name (2)", value: "y")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()
        controller.columnLayout.hiddenColumns = ["name (2)"]
        controller.gridModel.store.displayFormats = [nil, nil, .json]

        controller.deleteColumns([controller.columnNames.ids[0]])
        await controller.waitForPendingWork()

        #expect(controller.columnNames.displayNames == ["name", "city"])
        #expect(controller.filterState.filters.map(\.columnName) == ["name"])
        #expect(controller.filterState.applied?.filters.map(\.columnName) == ["name"])
        #expect(controller.columnLayout.hiddenColumns == ["name"])
        #expect(controller.gridModel.store.displayFormats == [nil, .json])
        #expect(column(controller, 1) == ["London"])

        controller.undoManager?.undo()
        await controller.waitForPendingWork()

        #expect(controller.filterState.applied?.filters.map(\.columnName) == ["name (2)"])
        #expect(controller.columnLayout.hiddenColumns == ["name (2)"])
        #expect(controller.gridModel.store.displayFormats == [nil, nil, .json])
    }

    @Test("Undoing a cell edit keeps the Display As and hidden columns chosen after it")
    func undoKeepsLaterColumnChoices() async throws {
        let (controller, _) = try await loaded("name,payload\nA,{}\nB,[]\n")
        controller.setCell(pageRow: 0, column: 0, text: "Z")
        controller.gridModel.store.displayFormats = [nil, .json]
        controller.columnLayout.hiddenColumns = ["name"]

        controller.undoManager?.undo()
        await controller.waitForPendingWork()

        #expect(column(controller, 0) == ["A", "B"])
        #expect(controller.gridModel.store.displayFormats == [nil, .json])
        #expect(controller.columnLayout.hiddenColumns == ["name"])
    }

    @Test("Inserting a column with a taken name leaves a filter on the column it was set on")
    func insertKeepsFilterOnItsColumn() async throws {
        let (controller, _) = try await loaded("name,name\nA,x\nB,y\n")
        controller.filterState.filters = [TableFilter(columnName: "name", value: "A")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()

        controller.insertColumn(named: "name", at: 0)
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()

        #expect(controller.columnNames.displayNames == ["name", "name (2)", "name (3)"])
        #expect(controller.filterState.applied?.filters.map(\.columnName) == ["name (2)"])
        #expect(column(controller, 1) == ["A"])
    }

    @Test("Splitting a filtered column drops its filter, reruns, and undo brings the filter back")
    func splitDropsFilterAndUndoRestoresIt() async throws {
        let (controller, _) = try await loaded("name,city\nA,Paris Nord\nB,London\n")
        controller.filterState.filters = [TableFilter(columnName: "city", filterOperator: .contains, value: "Paris")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()
        #expect(controller.visibleRowCount == 1)

        controller.splitColumn(controller.columnNames.ids[1], separator: .literal(" "))
        await controller.waitForPendingWork()

        #expect(controller.filterState.filters.isEmpty)
        #expect(controller.filterState.applied == nil)
        #expect(controller.visibleRowCount == 2)

        controller.undoManager?.undo()
        await controller.waitForPendingWork()

        #expect(controller.filterState.applied?.filters.map(\.columnName) == ["city"])
        #expect(controller.visibleRowCount == 1)
    }

    @Test("Undoing a column delete brings back its filter and sort")
    func undoDeleteRestoresFilterAndSort() async throws {
        let (controller, _) = try await loaded("n,tag\n3,a\n1,b\n2,a\n")
        controller.filterState.filters = [TableFilter(columnName: "tag", filterOperator: .equal, value: "a")]
        controller.applyCheckedFilters()
        await controller.waitForPendingWork()
        controller.updateSort(SortState(columns: [SortColumn(columnIndex: 0, direction: .ascending)]))
        await controller.waitForPendingWork()
        #expect(column(controller, 0) == ["2", "3"])
        controller.deleteColumns([controller.columnNames.ids[1]])
        await controller.waitForPendingWork()
        #expect(controller.filterState.filters.isEmpty)
        controller.undoManager?.undo()
        await controller.waitForPendingWork()
        #expect(controller.filterState.filters.map(\.columnName) == ["tag"])
        #expect(column(controller, 0) == ["2", "3"])
    }

    @Test("A character the file's encoding cannot hold saves once a UTF-8 save encoding is chosen")
    func saveEncodingOverridesTheFilesEncoding() async throws {
        let (controller, url) = try await loaded(data: Data([0x6E, 0x0A, 0x63, 0x61, 0x66, 0xE9, 0x0A]), fileExtension: "csv")
        #expect(controller.dialect?.encoding == .windows1252)
        controller.setCell(pageRow: 0, column: 0, text: "漢")
        let output = url.deletingLastPathComponent().appendingPathComponent("out.csv")
        #expect(throws: DataFileSaveError.self) {
            try controller.write(to: output, typeName: DataFileKind.commaSeparatedType)
        }
        controller.saveEncoding = .utf8
        try controller.write(to: output, typeName: DataFileKind.commaSeparatedType)
        #expect(try String(contentsOf: output, encoding: .utf8) == "n\n漢\n")
        controller.adoptWrittenDialect()
        #expect(controller.dialect?.encoding == .utf8)
    }

    private static let japaneseExport = """
    商品コード,商品名,在庫管理区分,ｻﾞｲｺｶﾝﾘｸﾌﾞﾝ
    10001,ソフトウェア保守,在庫管理する,ｻﾞｲｺｶﾝﾘｽﾙ
    10002,ポイント交換,在庫管理しない,ｻﾞｲｺｶﾝﾘｼﾅｲ
    10003,髙橋商店の注文,在庫管理する,ｻﾞｲｺｶﾝﾘｽﾙ

    """

    private func shiftJIS(_ text: String) throws -> Data {
        try #require(text.data(using: .shiftJIS, allowLossyConversion: false))
    }

    @Test("A Shift JIS export from Excel opens with its Japanese text")
    func shiftJISOpensReadable() async throws {
        let (controller, _) = try await loaded(data: try shiftJIS(Self.japaneseExport), fileExtension: "csv")
        #expect(controller.dialect?.encoding == .shiftJIS)
        #expect(controller.columnNames.displayNames == ["商品コード", "商品名", "在庫管理区分", "ｻﾞｲｺｶﾝﾘｸﾌﾞﾝ"])
        #expect(column(controller, 1) == ["ソフトウェア保守", "ポイント交換", "髙橋商店の注文"])
        #expect(controller.undecodableLineCount == 0)
    }

    @Test("A byte the encoding cannot read shows as a replacement character and is counted")
    func undecodableBytesAreCounted() async throws {
        var bytes = try shiftJIS(Self.japaneseExport)
        bytes.append(contentsOf: Array("10004,".utf8) + [0x82] + Array(",x,y\n".utf8))
        let (controller, _) = try await loaded(data: bytes, fileExtension: "csv")
        #expect(controller.dialect?.encoding == .shiftJIS)
        #expect(controller.undecodableLineCount == 1)
        #expect(column(controller, 1).last == "\u{FFFD}")
    }

    @Test("Saving an edited Shift JIS file keeps the untouched rows' bytes")
    func shiftJISSaveKeepsUntouchedRows() async throws {
        let original = try shiftJIS(Self.japaneseExport.replacingOccurrences(of: "\n", with: "\r\n"))
        let (controller, url) = try await loaded(data: original, fileExtension: "csv")
        controller.setCell(pageRow: 1, column: 1, text: "ポイント還元")
        let output = url.deletingLastPathComponent().appendingPathComponent("out.csv")
        try controller.write(to: output, typeName: DataFileKind.commaSeparatedType)
        let expected = try shiftJIS(
            Self.japaneseExport.replacingOccurrences(of: "ポイント交換", with: "ポイント還元")
                .replacingOccurrences(of: "\n", with: "\r\n")
        )
        #expect(try Data(contentsOf: output) == expected)
    }

    @Test("Reopening the file keeps the encoding chosen in File Properties")
    func reloadKeepsTheChosenEncoding() async throws {
        let (controller, url) = try await loaded(data: try shiftJIS(Self.japaneseExport), fileExtension: "csv")
        let kind = try #require(DataFileKind.classify(url))
        var chosen = try #require(controller.dialect)
        chosen.encoding = .windows1252
        controller.load(url: url, kind: kind, dialectOverride: chosen)
        await controller.waitForPendingWork()
        #expect(controller.dialect?.encoding == .windows1252)
        controller.load(url: url, kind: kind)
        await controller.waitForPendingWork()
        #expect(controller.loadState == .loaded)
        #expect(controller.dialect?.encoding == .windows1252)
    }

    @Test("Save As to a tab-separated file makes a later reload read tabs, even after a File Properties choice")
    func saveAsAdoptsTheWrittenDialect() async throws {
        let (controller, url) = try await loaded(data: try shiftJIS(Self.japaneseExport), fileExtension: "csv")
        let csvKind = try #require(DataFileKind.classify(url))
        var chosen = try #require(controller.dialect)
        chosen.encoding = .shiftJIS
        controller.load(url: url, kind: csvKind, dialectOverride: chosen)
        await controller.waitForPendingWork()

        let output = url.deletingLastPathComponent().appendingPathComponent("people.tsv")
        try controller.write(to: output, typeName: DataFileKind.tabSeparatedType)
        controller.adoptWrittenDialect()
        let tsvKind = try #require(DataFileKind.classify(output))
        controller.load(url: output, kind: tsvKind)
        await controller.waitForPendingWork()

        #expect(controller.dialect?.delimiter == DelimitedDialect.tab)
        #expect(controller.dialect?.encoding == .shiftJIS)
        #expect(column(controller, 1) == ["ソフトウェア保守", "ポイント交換", "髙橋商店の注文"])
    }

    @Test("Switching the header off after a File Properties choice survives a reload")
    func headerSwitchSurvivesAReload() async throws {
        let (controller, url) = try await loaded(data: try shiftJIS(Self.japaneseExport), fileExtension: "csv")
        let kind = try #require(DataFileKind.classify(url))
        let chosen = try #require(controller.dialect)
        controller.load(url: url, kind: kind, dialectOverride: chosen)
        await controller.waitForPendingWork()
        controller.setUsesFirstRowAsHeader(false)
        await controller.waitForPendingWork()
        controller.load(url: url, kind: kind)
        await controller.waitForPendingWork()
        #expect(controller.dialect?.hasHeaderRow == false)
        #expect(controller.totalRowCount == 4)
    }

    @Test("Saving in another encoding clears the unreadable-line count measured for the old one")
    func saveAsInAnotherEncodingClearsTheCount() async throws {
        var bytes = try shiftJIS(Self.japaneseExport)
        bytes.append(contentsOf: Array("10004,".utf8) + [0x82] + Array(",x,y\n".utf8))
        let (controller, url) = try await loaded(data: bytes, fileExtension: "csv")
        #expect(controller.undecodableLineCount == 1)
        controller.saveEncoding = .utf8
        try controller.write(to: url.deletingLastPathComponent().appendingPathComponent("out.csv"), typeName: DataFileKind.commaSeparatedType)
        controller.adoptWrittenDialect()
        #expect(controller.dialect?.encoding == .utf8)
        #expect(controller.undecodableLineCount == 0)
    }

    @Test("The working copy is a copy, so a change to the original does not reach an open file")
    func workingCopyIsAlwaysACopy() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("DataFileWorkingCopyTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("people.csv")
        try Data("a,b\n1,2\n".utf8).write(to: url)
        let workingCopy = try DataFileWorkingCopy()
        let snapshot = try await workingCopy.snapshot(of: url, kind: try #require(DataFileKind.classify(url)))
        #expect(snapshot != url)
        try Data("changed\n".utf8).write(to: url)
        #expect(try Data(contentsOf: snapshot) == Data("a,b\n1,2\n".utf8))
    }

    @Test("The cannot-store error names the row the grid shows, the column by name, and selects the row")
    func unencodableErrorNamesTheVisibleRow() async throws {
        let bytes = Data([0x6E, 0x61, 0x6D, 0x65, 0x2C, 0x6E, 0x0A, 0x7A, 0x6F, 0x65, 0x2C, 0x31, 0x0A]
            + [0x63, 0x61, 0x66, 0xE9, 0x2C, 0x32, 0x0A, 0x61, 0x70, 0x70, 0x6C, 0x65, 0x2C, 0x33, 0x0A])
        let (controller, url) = try await loaded(data: bytes, fileExtension: "csv")
        #expect(controller.dialect?.encoding == .windows1252)
        controller.updateSort(SortState(columns: [SortColumn(columnIndex: 0, direction: .ascending)]))
        await controller.waitForPendingWork()
        #expect(column(controller, 0) == ["apple", "caf\u{E9}", "zoe"])
        controller.setCell(pageRow: 1, column: 0, text: "漢")
        controller.selectRows(pageRows: [])
        let output = url.deletingLastPathComponent().appendingPathComponent("out.csv")
        #expect {
            try controller.write(to: output, typeName: DataFileKind.commaSeparatedType)
        } throws: { error in
            let message = error.localizedDescription
            return message.contains("Row 2") && message.contains("“name”") && message.contains("“漢”")
        }
        #expect(controller.selectedRowIndices == [1])
        #expect(controller.gridModel.selectedRowIDs.count == 1)
    }

    @Test("An invisible character is named by its code point")
    func invisibleCharactersAreNamed() {
        #expect(DataFileController.describe("\u{A0}") == "U+00A0 NO-BREAK SPACE")
        #expect(DataFileController.describe("漢") == "“漢”")
    }
}

extension GlobalStateSuites {
    @Suite(.recordingClipboard)
    @MainActor
    struct DataFileCopyRowsTests {
        @Test("Copy Rows writes a NULL or missing cell as empty and a tab or line break in a value as a space")
        func copyRowsKeepsEachRecordOnOneLine() async throws {
            let text = "{\"id\":1,\"name\":null,\"note\":\"a\\tb\"}\n{\"id\":2,\"note\":\"line1\\nline2\"}\n"
            let (controller, _) = try await DataFileFixture.open(data: Data(text.utf8), fileExtension: "jsonl", undoManager: UndoManager())
            let grid = DataFileFixture.grid(for: controller)
            controller.selectRows(pageRows: [0, 1])

            grid.copySelectedRows(nil)

            let clipboard = try #require(RecordingClipboard.current)
            #expect(clipboard.text == "1\t\ta b\n2\t\tline1 line2")
            #expect(clipboard.gridRows?.rows.last?.last == .text("line1\nline2"))
        }
    }
}
