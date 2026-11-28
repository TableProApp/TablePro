//
//  SidebarRenameEditor.swift
//  TablePro
//

import AppKit
import SwiftUI

// How the editor takes the keyboard: a rename that just began selects the name, one carried across a reload gets back
// the caret or selection it had.
internal enum SidebarRenameFocus: Equatable {
    case selectingAll
    case selecting(NSRange)
}

/// Where a source list's in-place rename editor goes. AppKit decides which cell a row gets and when, so the editor
/// follows the row being renamed, not a cell: it goes onto whichever cell that row is given in `viewFor`, and takes the
/// keyboard once the row is in the window, in `didAdd`. A view asked of a row AppKit has not laid out yet is a loose
/// one that AppKit later hands to another row, so a rename never asks for one (E2E F27).
@MainActor
internal enum SidebarRenameEditor {
    /// In `viewFor`: the renamed row shows the editor on the cell it was given, and a pooled cell handed to any other
    /// row drops the editor it carried from the row it showed before.
    internal static func place<Row: View>(
        in cell: RenamableSidebarCellView<Row>,
        isRenamedRow: Bool,
        text: () -> String,
        delegate: any NSTextFieldDelegate
    ) {
        if isRenamedRow {
            if !cell.isRenaming {
                cell.beginRename(text: text(), delegate: delegate)
            }
        } else if cell.isRenaming {
            cell.endRename()
        }
    }

    /// The row's cell once AppKit laid the row out in a window; nil before that.
    internal static func mountedCell<Cell: NSView>(atRow row: Int, in outlineView: NSOutlineView) -> Cell? {
        guard row >= 0,
              let cell = outlineView.view(atColumn: 0, row: row, makeIfNecessary: false) as? Cell,
              cell.window != nil else { return nil }
        return cell
    }

    /// False while the field is not in a window yet, so the caller keeps the focus for the row's arrival.
    @discardableResult
    internal static func focus(_ field: NSTextField?, in outlineView: NSOutlineView, _ focus: SidebarRenameFocus) -> Bool {
        guard let field, field.window != nil, let window = outlineView.window else { return false }
        guard field.currentEditor() == nil else { return true }
        window.makeFirstResponder(field)
        switch focus {
        case .selectingAll:
            field.currentEditor()?.selectAll(nil)
        case .selecting(let range):
            let length = (field.stringValue as NSString).length
            let location = min(range.location, length)
            field.currentEditor()?.selectedRange = NSRange(location: location, length: min(range.length, length - location))
        }
        return true
    }
}
