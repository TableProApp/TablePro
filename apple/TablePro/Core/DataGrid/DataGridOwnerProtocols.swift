import AppKit
import TableProPluginKit

enum DataGridCommand: Hashable, CaseIterable {
    case addRow
    case duplicateRows
    case deleteRows
    case undoDelete
    case pasteRows
    case moveRows
    case filterWithColumn
    case hideColumns
    case showRowsAsJSON
    case exportResults
    case shareResult
    case clearResults
    case searchAllRows
    case navigateForeignKey
    case highlightValues
    case displayAs
    case freezeColumns
    case valueFilter
    case copyAsSQL
    case loadUnloadedValues
    case wrapText
}

// What a grid of definitions copies besides its rows. The owner writes each, since only it knows the definitions.
enum DataGridDefinitionCopy {
    case names
    case statements
    case csvWithHeaders
    case json

    // The row formats a definition also has; the others apply to data only.
    init?(_ format: RowCopyFormat) {
        switch format {
        case .csvWithHeaders: self = .csvWithHeaders
        case .json: self = .json
        case .rows, .rowsWithHeaders, .csv, .markdown: return nil
        }
    }
}

enum DataGridLayoutScope: Equatable {
    case table(ColumnLayoutTableKey)
    case ephemeral
}

struct DataGridEngineTraits: Equatable {
    var databaseType: DatabaseType?
    var immutableColumns: Set<String> = []
    var usesTrueFalseBooleans = false
    var stringLiteralPrefix: String = ""
    var cellWriterSupport: CellWriterSupport = .none
    var supportsFieldRemoval = false
    // The database the rows came from, for the editors that read it (FK picker and preview, escaping).
    var connectionScope: DatabaseScope?
    // The Structure and Create Table type pickers list the connection's own types.
    var looksUpUserDefinedTypes = false

    static let none = DataGridEngineTraits()
}

@MainActor
protocol DataGridDataSource: AnyObject {
    var gridRows: TableRows { get }
    var gridChangeState: AnyChangeManager { get }
    var gridRowNumberOffset: Int { get }
    // A row's gutter number when the owner filters or sorts before the grid, so a filter never renumbers it. Nil
    // numbers it by its place in gridRows.
    func gridRowNumber(of rowID: RowID) -> Int?
    // The largest number gridRowNumber gives, which sizes the gutter.
    var gridRowNumberCeiling: Int? { get }
    var gridHighlightRules: [HighlightRule] { get }
    // The rows are one page of more, so Find counts what this page holds.
    var gridHasUnloadedRows: Bool { get }

    func gridVisualState(for rowID: RowID) -> RowVisualState?
    func gridTextTone(for rowID: RowID, column: DataGridColumn) -> NSColor?
    func gridAccessibilityText(for rowID: RowID, column: DataGridColumn) -> String?
    func gridCheckboxState(for rowID: RowID, column: DataGridColumn) -> Bool?
    func gridMenuOptions(for rowID: RowID, column: DataGridColumn) -> [GridMenuOption]?
    func gridSummaryColumnPolicy() -> SelectionSummaryColumnPolicy?
}

extension DataGridDataSource {
    var gridRowNumberOffset: Int { 0 }
    func gridRowNumber(of rowID: RowID) -> Int? { nil }
    var gridRowNumberCeiling: Int? { nil }
    var gridHighlightRules: [HighlightRule] { [] }
    var gridHasUnloadedRows: Bool { false }
    func gridVisualState(for rowID: RowID) -> RowVisualState? { nil }
    func gridTextTone(for rowID: RowID, column: DataGridColumn) -> NSColor? { nil }
    func gridAccessibilityText(for rowID: RowID, column: DataGridColumn) -> String? { nil }
    func gridCheckboxState(for rowID: RowID, column: DataGridColumn) -> Bool? { nil }
    func gridMenuOptions(for rowID: RowID, column: DataGridColumn) -> [GridMenuOption]? { nil }
    func gridSummaryColumnPolicy() -> SelectionSummaryColumnPolicy? { nil }
}

@MainActor
protocol DataGridActions: AnyObject {
    // The owner records one undoable step, updates its rows and reports back through model.apply(_:).
    func gridCommit(_ edits: [DataGridResolvedEdit], actionName: String) -> Bool
    // Return or a double-click on a grid that edits its rows elsewhere, as the Triggers list does in a sheet.
    func gridOpenRows(_ rowIDs: [RowID]) -> Bool
    func gridDeleteRows(_ rowIDs: [RowID])
    // True when the owner wrote the pasteboard itself (a format only it knows); false lets the grid copy.
    func gridCopyRows(_ rowIDs: [RowID]) -> Bool
    func gridCanCopyDefinitions(_ rowIDs: [RowID], as form: DataGridDefinitionCopy) -> Bool
    func gridCopyDefinitions(_ rowIDs: [RowID], as form: DataGridDefinitionCopy)
    // True when the owner ran its own Set Cells to Value over these cells (beyond the loaded page).
    func gridSetCellsToValue(_ cells: [(rowID: RowID, column: DataGridColumn)]) -> Bool
    func gridUndoDelete(_ rowIDs: [RowID])
    func gridAddRow()
    func gridDuplicateRows(_ rowIDs: [RowID])
    func gridCanPasteRows() -> Bool
    func gridPasteRows()
    func gridMoveRow(from source: RowID, toDisplayIndex destination: Int)
    func gridSortDidChange(_ sort: SortState)
    func gridConfirmDisplayOrderChange(then apply: @escaping @MainActor () -> Void)
    func gridFilterWithColumn(_ column: DataGridColumn)
    func gridHideColumn(_ column: DataGridColumn)
    func gridShowAllColumns()
    func gridRevealMaskedValues()
    func gridNavigateForeignKey(value: String, reference: JSONForeignKeyRef, intent: ReferenceOpenIntent)
    func gridShowRowsAsJSON(_ rowIDs: [RowID])
    func gridExportResults()
    func gridExportResults(_ rowIDs: [RowID])
    func gridShareResult()
    func gridClearResults()
    func gridImportData()
    func gridClearFilter()
    func gridEditFilter()
    func gridSearchAllRows(term: String)
    func gridValueConditionTarget(for column: DataGridColumn) -> GridValueConditionTarget?
    func gridSetCheckbox(_ isOn: Bool, rowIDs: [RowID], column: DataGridColumn)
    func gridLoadUnloadedValues(rowIDs: [RowID], columns: IndexSet?, completion: @escaping @MainActor (Bool) -> Void)
    var gridSQLExporter: (any DataGridSQLExporting)? { get }

    func gridColumnMenuItems(for column: DataGridColumn) -> [NSMenuItem]
    // `rowIDs` are the rows the menu acts on; `clickedRow` is the one right-clicked, inside them or alone.
    func gridRowMenuItems(for rowIDs: [RowID], clickedRow: RowID) -> [NSMenuItem]
    func gridCellMenuItems(for rowID: RowID, column: DataGridColumn) -> [NSMenuItem]
    func gridEmptySpaceMenu() -> NSMenu?
    func gridHighlightValuesMenuItem(for column: DataGridColumn) -> NSMenuItem?
}

extension DataGridActions {
    func gridOpenRows(_ rowIDs: [RowID]) -> Bool { false }
    func gridDeleteRows(_ rowIDs: [RowID]) {}
    func gridCopyRows(_ rowIDs: [RowID]) -> Bool { false }
    func gridCanCopyDefinitions(_ rowIDs: [RowID], as form: DataGridDefinitionCopy) -> Bool { false }
    func gridCopyDefinitions(_ rowIDs: [RowID], as form: DataGridDefinitionCopy) {}
    func gridSetCellsToValue(_ cells: [(rowID: RowID, column: DataGridColumn)]) -> Bool { false }
    func gridUndoDelete(_ rowIDs: [RowID]) {}
    func gridAddRow() {}
    func gridDuplicateRows(_ rowIDs: [RowID]) {}
    func gridCanPasteRows() -> Bool { false }
    func gridPasteRows() {}
    func gridMoveRow(from source: RowID, toDisplayIndex destination: Int) {}
    func gridSortDidChange(_ sort: SortState) {}
    func gridConfirmDisplayOrderChange(then apply: @escaping @MainActor () -> Void) { apply() }
    func gridFilterWithColumn(_ column: DataGridColumn) {}
    func gridHideColumn(_ column: DataGridColumn) {}
    func gridShowAllColumns() {}
    func gridRevealMaskedValues() {}
    func gridNavigateForeignKey(value: String, reference: JSONForeignKeyRef, intent: ReferenceOpenIntent) {}
    func gridShowRowsAsJSON(_ rowIDs: [RowID]) {}
    func gridExportResults() {}
    func gridExportResults(_ rowIDs: [RowID]) { gridExportResults() }
    func gridShareResult() {}
    func gridClearResults() {}
    func gridImportData() {}
    func gridClearFilter() {}
    func gridEditFilter() {}
    func gridSearchAllRows(term: String) {}
    func gridValueConditionTarget(for column: DataGridColumn) -> GridValueConditionTarget? { nil }
    func gridSetCheckbox(_ isOn: Bool, rowIDs: [RowID], column: DataGridColumn) {}
    func gridLoadUnloadedValues(rowIDs: [RowID], columns: IndexSet?, completion: @escaping @MainActor (Bool) -> Void) {
        completion(false)
    }
    var gridSQLExporter: (any DataGridSQLExporting)? { nil }
    func gridColumnMenuItems(for column: DataGridColumn) -> [NSMenuItem] { [] }
    func gridRowMenuItems(for rowIDs: [RowID], clickedRow: RowID) -> [NSMenuItem] { [] }
    func gridCellMenuItems(for rowID: RowID, column: DataGridColumn) -> [NSMenuItem] { [] }
    func gridEmptySpaceMenu() -> NSMenu? { nil }
    func gridHighlightValuesMenuItem(for column: DataGridColumn) -> NSMenuItem? { nil }
}

// Writes the statements when called, off the main actor for a long selection. Nil when no row makes one.
typealias DataGridStatementBuilder = @Sendable () -> String?

@MainActor
protocol DataGridSQLExporting: AnyObject {
    func canCopyAsInsert(_ rows: TableRows) -> Bool
    func canCopyAsUpdate(_ rows: TableRows, columns: [DataGridColumn]) -> Bool
    func insertStatements(for rowIDs: [RowID], columns: [DataGridColumn], in rows: TableRows) -> DataGridStatementBuilder?
    func updateStatements(for rowIDs: [RowID], columns: [DataGridColumn], in rows: TableRows) -> DataGridStatementBuilder?
    func inClause(values: [PluginCellValue], column: DataGridColumn) -> DataGridStatementBuilder?
}

@MainActor
protocol DataGridStateStore: AnyObject {
    var sortState: SortState { get set }
    var valueFilter: GridValueFilterState { get set }
    var columnLayout: ColumnLayoutState { get set }
    var displayFormats: [ValueDisplayFormat?] { get set }
    var selectionSnapshot: GridSelectionSnapshot { get set }
    var viewportAnchor: GridViewportPlacement? { get set }
    var wrapsText: Bool { get set }
    var layoutScope: DataGridLayoutScope { get }
}

@MainActor
final class InMemoryDataGridStateStore: DataGridStateStore {
    var sortState = SortState()
    var valueFilter = GridValueFilterState()
    var columnLayout = ColumnLayoutState()
    var displayFormats: [ValueDisplayFormat?] = []
    var selectionSnapshot = GridSelectionSnapshot.empty
    var viewportAnchor: GridViewportPlacement?
    var wrapsText = false
    let layoutScope: DataGridLayoutScope = .ephemeral

    init(columnLayout: ColumnLayoutState = ColumnLayoutState(), sortState: SortState = SortState()) {
        self.columnLayout = columnLayout
        self.sortState = sortState
    }
}

// A grid under a filter bar: Filter by Value writes the column's condition there instead of hiding loaded rows.
struct GridValueConditionTarget {
    let current: TableFilter?
    let columnType: ColumnType?
    let family: SQLTypeFamily?
    // False when the pick changes nothing, so nothing reloads and closes the popover.
    let apply: @MainActor (TableFilter?) -> Bool
}
