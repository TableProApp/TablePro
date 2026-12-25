//
//  DataGridViewController+Editing.swift
//  TablePro
//

import AppKit

@MainActor
final class DataGridEditingState {
    var session: DataGridEditSession?
    var suspendedField: DataGridSuspendedFieldEdit?
    var deferredCommit: (session: DataGridEditSession, text: String)?
    var isApplyingChange = false
    var isEndingField = false

    lazy var editingCellView = DataGridEditingCellView(frame: .zero)
    let fieldDelegate = DataGridFieldEditorDelegate()

    var textPopover: DataGridTextEditorPopover?

    var typedPopover: NSPopover?
    var typedPopoverRow: DataGridHeldRow?
    var typedPopoverPane: DataGridPane.Kind = .main
    var typedPopoverEdits = false
    // An array or vector editor with an edit: the draft lives in the view, and only its own Done stages it.
    var typedPopoverHoldsOwnDraft = false
    // What the typed editor holds; a close stages it, Cancel and Escape drop it.
    var typedPopoverSession: ValueEditSession?
    // Where a draft that cannot be staged goes when the grid closes the popover itself, so the text is never lost.
    var typedPopoverSpill: ((String) -> Void)?
    // The value window a drag turns the popover into (HIG Popovers: let people detach a popover); nil where none fits.
    var typedPopoverDetach: (() -> NSWindow?)?
    var typedPopoverDetachedWindow: NSWindow?
    let typedPopoverObserver = DataGridPopoverCloseObserver()

    weak var poppedOutEditor: ValueViewerWindowController?
    weak var poppedOutSession: ValueEditSession?
    var poppedOutRow: DataGridHeldRow?
    var poppedOutOrigin: ValueEditOrigin?

    var foreignKeyPreview: NSPopover?
    var foreignKeyPreviewModel: FKPreviewModel?
    var foreignKeyPreviewColumn: DataGridColumnID?
    var foreignKeyPreviewPane: DataGridPane.Kind = .main
}

extension DataGridViewController {
    var isEditingCell: Bool {
        let state = editingState
        if state.session != nil || state.suspendedField != nil { return true }
        return state.typedPopoverEdits && state.typedPopover != nil
    }

    var editedCell: GridCoord? {
        guard let session = editingState.session, session.editor == .field else { return nil }
        return session.cell
    }

    func editingCellView(in pane: DataGridPane, tableColumn: NSTableColumn, row: Int) -> NSView? {
        guard let session = editingState.session,
              session.editor == .field,
              session.pane == pane.kind,
              session.cell.row == row,
              pane.columnID(of: tableColumn) == session.target.columnID else { return nil }
        return editingState.editingCellView
    }

    @discardableResult
    func beginEditingCell(row: Int, displayColumn: Int) -> Bool {
        let coord = GridCoord(row: row, displayColumn: displayColumn)
        guard let cell = editCell(at: coord) else { return false }
        if model.selection.activeCell != coord || model.selection.hasMultipleCells {
            model.selectCell(coord)
            mirrorSelection()
        }
        reveal(row: row, displayColumn: displayColumn)
        let target = cell.target
        guard loadsUnloadedValue(of: cell, then: { $0.beginTextEditing(for: target) }) else { return false }
        return beginTextEditing(cell)
    }

    func beginEditingActiveCell() {
        if opensSelectedRowsElsewhere() { return }
        guard let active = model.selection.activeCell else { return }
        reveal(row: active.row, displayColumn: active.displayColumn)
        openEditor(at: active)
    }

    func commitCellEditing() -> Bool {
        var committed = true
        if let session = editingState.session {
            switch session.editor {
            case .field:
                committed = finishFieldEditing(commit: true)
            case .textPopover:
                committed = finishTextPopover(.commit(nil))
            }
        }
        flushDeferredCommit()
        // Owners end editing before a save or a reload. The value window stays to follow its row, so its edit is staged
        // with the rest, unless it is JSON that does not parse.
        if let valueWindow = editingState.poppedOutSession, valueWindow.isEdited, !valueWindow.holdsInvalidJSON {
            valueWindow.commit()
        }
        closeCellPopovers()
        return committed
    }

    func discardCellEditing() {
        editingState.deferredCommit = nil
        if let session = editingState.session {
            switch session.editor {
            case .field:
                finishFieldEditing(commit: false)
            case .textPopover:
                finishTextPopover(.cancel)
            }
        }
        editingState.poppedOutSession?.cancel()
        editingState.typedPopoverSession?.cancel()
        closeCellPopovers()
    }

    func handleCellDoubleClick(at cell: GridCoord) {
        if opensSelectedRowsElsewhere() { return }
        openEditor(at: cell)
    }

    private func opensSelectedRowsElsewhere() -> Bool {
        guard !model.configuration.isEditable, !model.selectedRowIDs.isEmpty else { return false }
        return model.actions?.gridOpenRows(model.selectedRowIDs) ?? false
    }

    func handleClickOnActiveCell(_ cell: GridCoord) {
        guard let clicked = editCell(at: cell), textEditableValue(of: clicked) != nil else { return }
        openEditor(at: cell)
    }

    func handleForeignKeyArrowClick(at cell: GridCoord, opensNewTab: Bool) {
        followForeignKey(at: cell, opensNewTab: opensNewTab)
    }

    func handleChevronClick(at cell: GridCoord) {
        openChevronEditor(at: cell)
    }

    func toggleForeignKeyPreview() {
        if editingState.foreignKeyPreview?.isShown == true {
            closeForeignKeyPreview()
            return
        }
        guard let active = model.selection.activeCell else { return }
        previewForeignKey(at: active)
    }

    func editingSelectionDidChange() {
        followActiveCellWithForeignKeyPreview()
    }

    func editingWillApply(_ change: DataGridChange) {
        editingState.isApplyingChange = true
        guard change.isStructural else { return }
        suspendFieldEditing(unmounting: change != .reload)
    }

    func editingDidApply(_ change: DataGridChange) {
        editingState.isApplyingChange = false
        flushDeferredCommit()
        guard change.isStructural else { return }
        resumeFieldEditing()
        followRowChangesWithPopovers()
    }
}

extension DataGridChange {
    var isStructural: Bool {
        switch self {
        case .reload, .columnsChanged, .rowsInserted, .rowsRemoved:
            return true
        case .columnMetadataChanged, .rowsUpdated, .allRowsRepainted, .columnBandReformatted:
            return false
        }
    }
}
