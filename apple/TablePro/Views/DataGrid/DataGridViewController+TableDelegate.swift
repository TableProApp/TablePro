//
//  DataGridViewController+TableDelegate.swift
//  TablePro
//

import AppKit
import TableProPluginKit

extension DataGridViewController: NSTableViewDataSource, NSTableViewDelegate {
    func numberOfRows(in tableView: NSTableView) -> Int {
        model.rowCount
    }

    // MARK: - Views

    func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
        guard let table = tableView as? DataGridTableView else { return nil }
        let rowView = (tableView.makeView(withIdentifier: Self.rowViewIdentifier, owner: nil) as? DataGridRowView) ?? DataGridRowView()
        rowView.identifier = Self.rowViewIdentifier
        rowView.controller = self
        rowView.gridTable = table
        rowView.redrawCells()
        return rowView
    }

    func tableView(_ tableView: NSTableView, didAdd rowView: NSTableRowView, forRow row: Int) {
        rowView.isEmphasized = gridHasFocus
    }

    // Nil for every drawn cell: only the edit cell and, while an assistive client is attached, the accessibility cells mount.
    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard let tableColumn, let pane = container.pane(of: tableView) else { return nil }
        if let editing = editingCellView(in: pane, tableColumn: tableColumn, row: row) {
            return editing
        }
        guard pane.isMain, DataGridAccessibility.isActive, mountsAccessibilityCell(forRow: row, tableColumn: tableColumn) else { return nil }
        return accessibilityCellView(for: tableColumn, row: row)
    }

    static let rowViewIdentifier = NSUserInterfaceItemIdentifier("DataGridRowView")

    // Asked only while the grid wraps (see responds(to:)). A row not measured yet stands one line tall.
    func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
        rowHeight(forRow: row, in: tableView)
    }

    // AppKit asks once per search, not once per row: the grid scans the active column itself, reads the display
    // formats once, compares raw text for a plain column, and never inserts into RowDisplayCache (which the
    // per-row typeSelectStringFor path did, evicting the visible rows on a miss).
    func tableView(
        _ tableView: NSTableView,
        nextTypeSelectMatchFromRow startRow: Int,
        toRow endRow: Int,
        for searchString: String
    ) -> Int {
        guard tableView === main.tableView, !searchString.isEmpty else { return -1 }
        let position = model.selection.activeCell?.displayColumn ?? 0
        guard let column = model.columns.column(at: position) else { return -1 }
        let rows = model.rows
        let count = model.rowCount
        guard count > 0 else { return -1 }

        let dataIndex = column.dataIndex
        let formats = model.store.displayFormats
        let displayFormat = dataIndex < formats.count ? formats[dataIndex] : nil
        let databaseType = model.configuration.traits.databaseType
        let columnType = column.type
        // A plain text or number column reads raw; a format, date, vector or blob column goes through the
        // formatter so a search matches what the cell shows.
        let needsFormatter = displayFormat != nil || columnType.map {
            $0.isDateType || $0.isVectorType || BlobFormattingService.shared.requiresFormatting(columnType: $0)
        } ?? false
        let dates = needsFormatter ? DateFormattingService.shared.renderer : nil

        return DataGridTypeSelect.firstMatch(count: count, startRow: startRow, endRow: endRow, prefix: searchString) { displayRow in
            guard let storageIndex = model.order.storageIndex(at: displayRow, in: rows) else { return nil }
            // value(at:) reads the store when there is one and the in-memory buffer otherwise (Structure, data files),
            // without inserting into RowDisplayCache the way the old per-row typeSelectStringFor did.
            let value = rows.value(at: storageIndex, column: dataIndex)
            guard let dates else { return value.asText ?? "" }
            let formatted = CellDisplayFormatter.display(
                value, columnType: columnType, displayFormat: displayFormat, databaseType: databaseType, dates: dates
            )
            return formatted.text ?? value.asText ?? ""
        }
    }

    // MARK: - Selection

    func tableViewSelectionDidChange(_ notification: Notification) {
        guard let table = notification.object as? NSTableView, let pane = container.pane(of: table) else { return }
        tableSelectionDidChange(in: pane)
    }

    // MARK: - Header

    func tableView(_ tableView: NSTableView, sortDescriptorsDidChange oldDescriptors: [NSSortDescriptor]) {
        guard let pane = container.pane(of: tableView) else { return }
        sortDescriptorsDidChange(in: pane)
    }

    func tableView(_ tableView: NSTableView, mouseDownInHeaderOf tableColumn: NSTableColumn) {
        guard let pane = container.pane(of: tableView) else { return }
        headerPressed(tableColumn, in: pane)
    }

    func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn) {
        guard let pane = container.pane(of: tableView) else { return }
        headerClicked(tableColumn, in: pane)
    }

    func tableViewColumnDidResize(_ notification: Notification) {
        guard let table = notification.object as? NSTableView,
              let pane = container.pane(of: table),
              let column = notification.userInfo?["NSTableColumn"] as? NSTableColumn else { return }
        columnDidResize(column, in: pane)
    }

    func tableViewColumnDidMove(_ notification: Notification) {
        guard let table = notification.object as? NSTableView,
              let pane = container.pane(of: table),
              let oldIndex = notification.userInfo?["NSOldColumn"] as? Int,
              let newIndex = notification.userInfo?["NSNewColumn"] as? Int else { return }
        columnDidMove(from: oldIndex, to: newIndex, in: pane)
    }

    func tableView(_ tableView: NSTableView, shouldReorderColumn columnIndex: Int, toColumn newColumnIndex: Int) -> Bool {
        guard let pane = container.pane(of: tableView) else { return false }
        return shouldReorderColumn(columnIndex, to: newColumnIndex, in: pane)
    }

    // The divider double-click, measured from the loaded display strings.
    func tableView(_ tableView: NSTableView, sizeToFitWidthOfColumn column: Int) -> CGFloat {
        guard let pane = container.pane(of: tableView), column >= 0, column < tableView.tableColumns.count else { return 0 }
        let tableColumn = tableView.tableColumns[column]
        guard let id = pane.columnID(of: tableColumn), let dataColumn = model.columns.column(id: id) else {
            return tableColumn.width
        }
        return fittedWidth(for: dataColumn)
    }

    // MARK: - Row reorder

    func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
        guard tableView === frozen.tableView, canDragRows(fromRowNumberAt: row) else { return nil }
        return rowDragPasteboardItem(forRow: row)
    }

    // Every gap opens in one pane only, so the drop marks the row itself (.regular feedback, critic A M7).
    func tableView(
        _ tableView: NSTableView,
        validateDrop info: any NSDraggingInfo,
        proposedRow row: Int,
        proposedDropOperation dropOperation: NSTableView.DropOperation
    ) -> NSDragOperation {
        guard model.configuration.rowReorder.isEnabled,
              info.draggingSource as? NSTableView === frozen.tableView,
              info.draggingPasteboard.availableType(from: [Self.rowDragType]) != nil else { return [] }
        if dropOperation != .above {
            tableView.setDropRow(row, dropOperation: .above)
        }
        return .move
    }

    func tableView(
        _ tableView: NSTableView,
        acceptDrop info: any NSDraggingInfo,
        row: Int,
        dropOperation: NSTableView.DropOperation
    ) -> Bool {
        guard model.configuration.rowReorder.isEnabled,
              let item = info.draggingPasteboard.pasteboardItems?.first,
              let fromRow = item.string(forType: Self.rowDragType).flatMap({ Int($0) }),
              fromRow != row, fromRow != row - 1,
              let rowID = model.rowID(at: fromRow),
              let actions = model.actions else { return false }
        actions.gridMoveRow(from: rowID, toDisplayIndex: row)
        return true
    }
}

extension DataGridViewController: NSMenuDelegate {
    // Built from clickedRow and clickedColumn, so AppKit draws the clicked-row ring and the selection does not move.
    func menuNeedsUpdate(_ menu: NSMenu) {
        // The header menu comes built, and has this delegate only so its opening is seen.
        guard let pane = panes.first(where: { $0.tableView.menu === menu }) else { return }
        menu.removeAllItems()
        let table = pane.tableView
        let row = table.clickedRow
        let built: NSMenu?
        if row >= 0 {
            let column = table.clickedColumn
            var position: Int?
            if column >= 0, case .data(let id)? = pane.slot(atTableIndex: column, columns: model.columns) {
                position = model.columns.displayPosition(of: id)
            }
            built = rowMenu(forRow: row, displayColumn: position, in: pane.kind)
        } else {
            built = emptySpaceMenu()
        }
        guard let built else { return }
        let items = built.items
        built.removeAllItems()
        items.forEach(menu.addItem)
    }

    func headerMenu(forTableColumn tableColumn: NSTableColumn, in kind: DataGridPane.Kind) -> NSMenu? {
        let pane = container.pane(kind)
        guard let id = pane.columnID(of: tableColumn), let column = model.columns.column(id: id) else { return nil }
        let menu = headerMenu(for: column)
        menu?.delegate = self
        return menu
    }

    func menuWillOpen(_ menu: NSMenu) {
        isShowingContextMenu = true
    }

    func menuDidClose(_ menu: NSMenu) {
        isShowingContextMenu = false
    }
}
