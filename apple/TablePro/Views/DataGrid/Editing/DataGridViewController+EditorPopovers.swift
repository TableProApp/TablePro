//
//  DataGridViewController+EditorPopovers.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProPluginKit

extension DataGridViewController {
    // An .applicationDefined popover the grid forgot would strand on screen.
    @discardableResult
    func presentTypedPopover<Content: View>(
        for cell: DataGridEditCell,
        edits: Bool,
        keepsOwnDraft: Bool = false,
        session: ValueEditSession? = nil,
        spill: ((String) -> Void)? = nil,
        contentSize: NSSize? = nil,
        behavior: NSPopover.Behavior = .semitransient,
        detach: (() -> NSWindow?)? = nil,
        @ViewBuilder content: (_ dismiss: @escaping () -> Void) -> Content
    ) -> NSPopover? {
        endOpenTextEditor()
        closeTypedPopover()
        reveal(row: cell.coord.row, displayColumn: cell.coord.displayColumn)
        guard let frame = cellFrame(of: cell.coord) else { return nil }
        let popover = PopoverPresenter.make(contentSize: contentSize, behavior: behavior, content: content)
        let state = editingState
        state.typedPopover = popover
        state.typedPopoverRow = heldRow(cell)
        state.typedPopoverPane = frame.pane.kind
        state.typedPopoverEdits = edits
        state.typedPopoverKeepsOwnDraft = keepsOwnDraft
        state.typedPopoverSession = session
        state.typedPopoverSpill = spill
        state.typedPopoverDetach = detach
        state.typedPopoverDetachedWindow = nil
        state.typedPopoverObserver.shouldDetach = { [weak self] candidate in
            self?.editingState.typedPopover === candidate && self?.editingState.typedPopoverDetach != nil
        }
        state.typedPopoverObserver.detachableWindow = { [weak self] candidate in
            self?.typedPopoverDetachableWindow(candidate)
        }
        state.typedPopoverObserver.onClose = { [weak self] closed in
            self?.typedPopoverDidClose(closed)
        }
        state.typedPopoverObserver.shouldClose = { [weak self] closing in
            self?.typedPopoverShouldClose(closing) ?? true
        }
        state.typedPopoverObserver.willClose = { [weak self] closing in
            self?.typedPopoverWillClose(closing)
        }
        popover.delegate = state.typedPopoverObserver
        if frame.pane.tableView.window?.isVisible == true {
            popover.show(relativeTo: frame.rect, of: frame.pane.tableView, preferredEdge: .maxY)
        }
        return popover
    }

    func closeTypedPopover() {
        guard let popover = editingState.typedPopover else { return }
        popover.close()
        typedPopoverDidClose(popover)
    }

    // HIG Popovers: "Always save work when automatically closing a nonmodal popover." Only Cancel and Escape drop it.
    private func typedPopoverDidClose(_ popover: NSPopover) {
        let state = editingState
        guard state.typedPopover === popover else { return }
        let edits = state.typedPopoverEdits
        let session = state.typedPopoverSession
        let spill = state.typedPopoverSpill
        state.typedPopover = nil
        state.typedPopoverRow = nil
        state.typedPopoverEdits = false
        state.typedPopoverKeepsOwnDraft = false
        state.typedPopoverSession = nil
        state.typedPopoverSpill = nil
        state.typedPopoverDetach = nil
        // AppKit shows a detached popover's window itself; one it did not show is shown here, so the value is never lost.
        if let window = state.typedPopoverDetachedWindow {
            state.typedPopoverDetachedWindow = nil
            if !window.isVisible {
                window.makeKeyAndOrderFront(nil)
            }
            SecondaryWindowShell.focusFirstTextInput(in: window)
        }
        if let session, session.isEdited {
            if !session.holdsUnstageableDraft {
                session.commit()
            } else if let spill {
                spill(session.draft)
            }
        }
        if edits {
            model.editingDidEnd()
        }
    }

    // The draft moves into the window, so the popover's own close stages nothing.
    private func typedPopoverDetachableWindow(_ popover: NSPopover) -> NSWindow? {
        let state = editingState
        guard state.typedPopover === popover, let detach = state.typedPopoverDetach,
              let window = detach() else { return nil }
        state.typedPopoverDetachedWindow = window
        return window
    }

    // A click outside over a draft that cannot be staged keeps the popover open, and the editor says why.
    private func typedPopoverShouldClose(_ popover: NSPopover) -> Bool {
        let state = editingState
        guard state.typedPopover === popover, let session = state.typedPopoverSession,
              !Self.isCancelEvent(NSApp.currentEvent), session.holdsUnstageableDraft else { return true }
        session.refusedClose = true
        return false
    }

    // AppKit closes a popover on Escape itself, past the editor's Cancel button, so the event says which close this is.
    private func typedPopoverWillClose(_ popover: NSPopover) {
        guard editingState.typedPopover === popover, Self.isCancelEvent(NSApp.currentEvent) else { return }
        editingState.typedPopoverSession?.cancel()
    }

    static func isCancelEvent(_ event: NSEvent?) -> Bool {
        guard let event, event.type == .keyDown else { return false }
        let modifiers = event.modifierFlags.intersection([.command, .shift, .option, .control])
        if modifiers.isEmpty, event.charactersIgnoringModifiers == "\u{1B}" { return true }
        return modifiers == .command && event.charactersIgnoringModifiers == "."
    }

    // Leaving a value window for good: an edit that stages goes in; one that cannot (JSON that does not parse, a refused
    // value) keeps its window open and detached, so the text can still be copied.
    func releasePoppedOutEditor() {
        let state = editingState
        guard let session = state.poppedOutSession, session.isEdited else {
            closePoppedOutEditor()
            return
        }
        if !session.holdsInvalidJSON, session.commit() == .staged {
            closePoppedOutEditor()
            return
        }
        session.rowWentAway()
        state.poppedOutRow = nil
        state.poppedOutOrigin = nil
        state.poppedOutSession = nil
        state.poppedOutEditor = nil
    }

    // The window follows its record only within the table and column list it was read from.
    func adoptPoppedOutEditor(_ window: ValueViewerWindowController, session: ValueEditSession, row: DataGridHeldRow) {
        let state = editingState
        state.poppedOutEditor = window
        state.poppedOutSession = session
        state.poppedOutRow = row
        state.poppedOutOrigin = ValueEditOrigin(table: model.configuration.recordTable, columns: model.rows.columns)
    }

    func closePoppedOutEditor() {
        let state = editingState
        state.poppedOutRow = nil
        state.poppedOutOrigin = nil
        state.poppedOutSession = nil
        guard let window = state.poppedOutEditor else { return }
        state.poppedOutEditor = nil
        window.close()
    }

    func closeCellPopovers() {
        if editingState.session == nil, let viewer = editingState.textPopover {
            viewer.onEnd = nil
            viewer.end(.cancel)
            editingState.textPopover = nil
        }
        closeTypedPopover()
        closeForeignKeyPreview()
    }

    func refreshHeldRows() {
        let state = editingState
        let rows = model.rows
        func refreshed(_ held: DataGridHeldRow?) -> DataGridHeldRow? {
            guard let held, let row = rows.row(withID: held.target.rowID) else { return held }
            return DataGridHeldRow(target: held.target, values: row.values)
        }
        state.typedPopoverRow = refreshed(state.typedPopoverRow)
        state.poppedOutRow = refreshed(state.poppedOutRow)
    }

    func followRowChangesWithPopovers() {
        let state = editingState
        if let session = state.session, session.editor == .textPopover, let popover = state.textPopover {
            let held = DataGridHeldRow(target: session.target, values: session.originalRow)
            if let cell = editCell(for: held), let frame = cellFrame(of: cell.coord), frame.pane.kind == session.pane {
                state.session?.cell = cell.coord
                // Moving a popover that is not on screen raises "window must exist" in NSPopover.
                if popover.popover.isShown {
                    popover.popover.positioningRect = frame.rect
                }
            } else {
                finishTextPopover(.cancel)
            }
        } else if let viewer = state.textPopover, state.session == nil {
            viewer.onEnd = nil
            viewer.end(.cancel)
            state.textPopover = nil
        }
        if let held = state.typedPopoverRow, let popover = state.typedPopover {
            if let cell = editCell(for: held), let frame = cellFrame(of: cell.coord), frame.pane.kind == state.typedPopoverPane {
                if popover.isShown {
                    popover.positioningRect = frame.rect
                }
            } else {
                // A reload hands ids out by position, so the draft must not stage under the old one. JSON moves into
                // the value window, which finds its record by key.
                if let session = state.typedPopoverSession {
                    if session.isEdited, let spill = state.typedPopoverSpill {
                        spill(session.draft)
                    }
                    session.cancel()
                }
                closeTypedPopover()
            }
        }
        if let held = state.poppedOutRow {
            followPoppedOutRow(held)
        }
        // The value filter lists the values it opened over, which a reload, insert or removal makes stale.
        dismissValueFilterPopover()
        followActiveCellWithForeignKeyPreview()
    }
}

extension DataGridViewController {
    // The detached window needs no cell to point at, so it follows its record to wherever the page put it, and stays
    // open saying so once the page no longer has it.
    private func followPoppedOutRow(_ held: DataGridHeldRow) {
        let state = editingState
        guard state.poppedOutEditor != nil, let session = state.poppedOutSession else {
            state.poppedOutRow = nil
            state.poppedOutOrigin = nil
            return
        }
        guard state.poppedOutOrigin == ValueEditOrigin(table: model.configuration.recordTable, columns: model.rows.columns)
        else {
            state.poppedOutRow = nil
            state.poppedOutOrigin = nil
            session.rowWentAway()
            return
        }
        let keyColumns = model.configuration.primaryKeyColumns.compactMap { model.rows.columns.firstIndex(of: $0) }
        switch ValueEditRowLocator.locate(
            rowID: held.target.rowID,
            values: held.values,
            in: model.rows,
            keyColumns: keyColumns
        ) {
        case .unchanged:
            return
        case .moved(let row):
            let target = DataGridEditTarget(rowID: row.id, columnID: held.target.columnID)
            state.poppedOutRow = DataGridHeldRow(target: target, values: row.values)
            let value = model.columns.column(id: target.columnID).map { row[$0.dataIndex].asText } ?? nil
            session.retarget(to: poppedOutStager(for: target, format: session.format), value: value)
        case .gone:
            state.poppedOutRow = nil
            state.poppedOutOrigin = nil
            session.rowWentAway()
        }
    }
}

// A popover that closes itself (Escape, a click outside, its own Done) reaches the grid here.
@MainActor
final class DataGridPopoverCloseObserver: NSObject, NSPopoverDelegate {
    var onClose: (@MainActor (NSPopover) -> Void)?
    var shouldClose: (@MainActor (NSPopover) -> Bool)?
    var willClose: (@MainActor (NSPopover) -> Void)?
    var shouldDetach: (@MainActor (NSPopover) -> Bool)?
    var detachableWindow: (@MainActor (NSPopover) -> NSWindow?)?

    func popoverShouldDetach(_ popover: NSPopover) -> Bool {
        shouldDetach?(popover) ?? false
    }

    func detachableWindow(for popover: NSPopover) -> NSWindow? {
        detachableWindow?(popover)
    }

    func popoverShouldClose(_ popover: NSPopover) -> Bool {
        shouldClose?(popover) ?? true
    }

    func popoverWillClose(_ notification: Notification) {
        guard let popover = notification.object as? NSPopover else { return }
        willClose?(popover)
    }

    // Names the popover that closed: a replaced one finishes animating out after the next is shown.
    func popoverDidClose(_ notification: Notification) {
        guard let popover = notification.object as? NSPopover else { return }
        onClose?(popover)
    }
}
