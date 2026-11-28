//
//  FavoritesOutlineCoordinator+Rename.swift
//  TablePro
//

import AppKit
import SwiftUI

/// Renaming a folder in place, in the cell's own field.
///
/// The `NSTextFieldDelegate` conformance itself lives on the main declaration: a generic class
/// cannot adopt an `@objc` protocol from an extension.
///
/// The session is the edit; a cell only shows it (`SidebarRenameEditor`).
extension FavoritesOutlineCoordinator {
    internal func applyRenameState() {
        guard let outlineView else { return }
        switch FavoritesRenameResolver.decide(
            session: renameSession,
            requestedFolderId: owner.input.renamingFolderId,
            nodeIds: Set(visibleNodeIds())
        ) {
        case .keep:
            return
        case .cancel:
            endRename(commit: false)
            // A request for another folder outlives the rename it replaced.
            if owner.input.renamingFolderId != nil {
                applyRenameState()
            }
        case .begin(let nodeId):
            guard let folderId = owner.input.renamingFolderId else { return }
            beginRename(folderId: folderId, nodeId: nodeId, in: outlineView)
        }
    }

    /// A reload drops every cell view. The edit comes back on the row's new cell with what was typed
    /// and where the caret was, or ends when its row is gone. One that never had the keyboard keeps
    /// the focus it was waiting for.
    internal func restoreRenameAfterReload() {
        guard let session = renameSession, let outlineView else { return }
        guard let node = node(forId: session.nodeId), outlineView.row(forItem: node) >= 0 else {
            endRename(commit: false)
            return
        }
        let end = NSRange(location: ((session.pendingName ?? "") as NSString).length, length: 0)
        let focus = renameFocus ?? .selecting(session.selection ?? end)
        showRenameEditor(of: node, in: outlineView, focus: focus)
    }

    /// The field gives the keyboard back before its cell goes, under a flag that keeps that end of
    /// editing from committing.
    internal func suspendRenameForReload() {
        guard let session = renameSession, let outlineView,
              let cell = cell(forNodeId: session.nodeId, in: outlineView), cell.isRenaming,
              let field = cell.editor else { return }
        renameSession?.pendingName = field.stringValue
        guard let editor = field.currentEditor() else { return }
        renameSession?.selection = editor.selectedRange
        isSuspendingRename = true
        outlineView.window?.makeFirstResponder(outlineView)
        isSuspendingRename = false
    }

    internal func focusRenameEditor(onArrivalOf row: Int, in outlineView: NSOutlineView) {
        guard let focus = renameFocus, let session = renameSession,
              (outlineView.item(atRow: row) as? FavoritesOutlineNode)?.id == session.nodeId,
              let cell: FavoritesOutlineCellView<Row> = SidebarRenameEditor.mountedCell(atRow: row, in: outlineView)
        else { return }
        show(session, in: cell, in: outlineView, focus)
    }

    private func beginRename(folderId: UUID, nodeId: String, in outlineView: NSOutlineView) {
        guard let node = node(forId: nodeId),
              case .query(let favoriteNode) = node.kind,
              let folder = favoriteNode.asFolder,
              outlineView.row(forItem: node) >= 0 else { return }
        renameSession = FavoritesRenameSession(
            folderId: folderId, nodeId: nodeId, pendingName: folder.name
        )
        showRenameEditor(of: node, in: outlineView, focus: .selectingAll)
    }

    /// A row not laid out yet gets the editor from `viewFor` and the keyboard on its arrival.
    private func showRenameEditor(
        of node: FavoritesOutlineNode,
        in outlineView: NSOutlineView,
        focus: SidebarRenameFocus
    ) {
        let row = outlineView.row(forItem: node)
        guard row >= 0, let session = renameSession else { return }
        renameFocus = focus
        outlineView.scrollRowToVisible(row)
        guard let cell: FavoritesOutlineCellView<Row> = SidebarRenameEditor.mountedCell(atRow: row, in: outlineView)
        else { return }
        show(session, in: cell, in: outlineView, focus)
    }

    private func show(
        _ session: FavoritesRenameSession,
        in cell: FavoritesOutlineCellView<Row>,
        in outlineView: NSOutlineView,
        _ focus: SidebarRenameFocus
    ) {
        SidebarRenameEditor.place(in: cell, isRenamedRow: true, text: { session.pendingName ?? "" }, delegate: self)
        if SidebarRenameEditor.focus(cell.editor, in: outlineView, focus) {
            renameFocus = nil
        }
    }

    internal func endRename(commit: Bool) {
        guard let session = renameSession else { return }
        renameSession = nil
        renameFocus = nil
        /// The field is the authority while it shows the edit. `pendingName` is the fallback for when
        /// the row has no cell showing it, which keeps every keystroke through `controlTextDidChange`.
        var value = session.pendingName ?? ""
        if let outlineView, let cell = cell(forNodeId: session.nodeId, in: outlineView), cell.isRenaming {
            let wasEditing = cell.editor?.currentEditor() != nil
            value = cell.endRename()
            if wasEditing {
                outlineView.window?.makeFirstResponder(outlineView)
            }
        }
        guard commit,
              let node = node(forId: session.nodeId),
              case .query(let favoriteNode) = node.kind,
              let folder = favoriteNode.asFolder else {
            owner.actions.cancelRename(session.folderId)
            return
        }
        owner.actions.commitRename(folder, value)
    }

    private func cell(
        forNodeId nodeId: String,
        in outlineView: NSOutlineView
    ) -> FavoritesOutlineCellView<Row>? {
        guard let node = node(forId: nodeId) else { return nil }
        let row = outlineView.row(forItem: node)
        guard row >= 0 else { return nil }
        return outlineView.view(atColumn: 0, row: row, makeIfNecessary: false)
            as? FavoritesOutlineCellView<Row>
    }
}
