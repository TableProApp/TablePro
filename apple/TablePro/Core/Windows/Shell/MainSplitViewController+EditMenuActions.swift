//
//  MainSplitViewController+EditMenuActions.swift
//  TablePro
//

import AppKit

// The main window answers Copy Rows, Copy with Headers and Copy as JSON for a grid that does not have focus.
extension MainSplitViewController: GridRowCopyCommandResponding {}

extension MainSplitViewController: RowDeleteCommandResponding {}

// Fallback responders; paste: must be here, or AppKit disables Paste and the disabled item swallows Cmd+V window-wide.
extension MainSplitViewController {
    @objc func undo(_ sender: Any?) {
        commandActions?.undoChange()
    }

    @objc func redo(_ sender: Any?) {
        commandActions?.redoChange()
    }

    var undoTitle: String {
        commandActions?.resolvedUndoTitle ?? String(localized: "Undo")
    }

    var redoTitle: String {
        commandActions?.resolvedRedoTitle ?? String(localized: "Redo")
    }

    @objc func copy(_ sender: Any?) {
        guard let actions = commandActions else { return }
        if actions.hasRowSelection {
            actions.copySelectedRowsInCopyFormat()
            return
        }
        actions.copyTableNames()
    }

    @objc func paste(_ sender: Any?) {
        commandActions?.pasteRows()
    }

    @objc func delete(_ sender: Any?) {
        if let tree = focusedObjectTree {
            tree.performKeyboardDrop()
            return
        }
        commandActions?.deleteSelectedRows()
    }

    @objc func copySelectedRows(_ sender: Any?) {
        commandActions?.copySelectedRows()
    }

    @objc func copyRowsWithHeaders(_ sender: Any?) {
        commandActions?.copySelectedRowsWithHeaders()
    }

    @objc func copyRowsAsJson(_ sender: Any?) {
        commandActions?.copySelectedRowsAsJson()
    }

    @objc func clearSelection(_ sender: Any?) {
        guard !EditorEventRouter.shared.handleEscapeFromMenu() else { return }
        NSApp.sendAction(#selector(NSResponder.cancelOperation(_:)), to: nil, from: nil)
    }

    // Reached when no editor or grid has focus: a table tab's grid finds, else the window's editor, so sidebar Cmd+F works.
    @objc func performFind(_ sender: Any?) {
        if let finder = findableTerminal?.finder { return finder.showFind() }
        guard commandActions?.canUseTableResultCommands == true else {
            EditorEventRouter.shared.showFindPanelForKeyWindow()
            return
        }
        commandActions?.showFindBar()
    }

    // The grid's find bar has a replacement field and reads a selected cell as a term, so both follow Find.
    @objc func performFindAndReplace(_ sender: Any?) {
        guard commandActions?.canUseTableResultCommands == true else {
            EditorEventRouter.shared.showFindAndReplacePanelForKeyWindow()
            return
        }
        commandActions?.showFindBar(replace: true)
    }

    @objc func useSelectionForFind(_ sender: Any?) {
        if let finder = findableTerminal?.finder { return finder.useSelectionForFind() }
        guard menuValidationContext.usesGridSelectionForFind else {
            EditorEventRouter.shared.useSelectionForFindInKeyWindow()
            return
        }
        commandActions?.useGridSelectionForFind()
    }

    @objc func findNext(_ sender: Any?) {
        if let finder = findableTerminal?.finder { return finder.stepFind(older: false) }
        guard commandActions?.hasActiveGridFind == true else {
            EditorEventRouter.shared.findNext()
            return
        }
        commandActions?.stepFindForward()
    }

    @objc func findPrevious(_ sender: Any?) {
        if let finder = findableTerminal?.finder { return finder.stepFind(older: true) }
        guard commandActions?.hasActiveGridFind == true else {
            EditorEventRouter.shared.findPrevious()
            return
        }
        commandActions?.stepFindBackward()
    }

    @objc func jumpToColumn(_ sender: Any?) {
        commandActions?.showColumnJump()
    }

    @objc func addRow(_ sender: Any?) {
        commandActions?.addNewRow()
    }

    @objc func duplicateRow(_ sender: Any?) {
        commandActions?.duplicateRow()
    }

    // Rows only: Edit > Delete also drops the tables selected in the sidebar, which a Data menu item never should.
    @objc func deleteSelectedRows(_ sender: Any?) {
        commandActions?.deleteSelectedDataGridRows()
    }

    @objc func editDocument(_ sender: Any?) {
        commandActions?.editDocument()
    }

    @objc func insertDocument(_ sender: Any?) {
        commandActions?.insertDocument()
    }

    @objc func restorePreviousValues(_ sender: Any?) {
        commandActions?.restorePreviousValues()
    }
}
