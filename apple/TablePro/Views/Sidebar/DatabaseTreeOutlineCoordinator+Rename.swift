//
//  DatabaseTreeOutlineCoordinator+Rename.swift
//  TablePro
//

import AppKit

/// Renaming a row of the object tree in the cell's own field.
///
/// The `NSTextFieldDelegate` conformance itself lives on the main declaration, because the
/// callbacks are `@objc` and reach the coordinator rather than this extension. The session is the
/// edit; a cell only shows it (`SidebarRenameEditor`).
extension DatabaseTreeOutlineCoordinator {
    /// `isRecentRow` is the clicked row, not the object. A table is drawn twice when it is also in
    /// Recent, and editing the section row instead would put the field on a row the user did not
    /// click, or on no row at all while that section is collapsed.
    internal func beginRename(_ target: DatabaseTreeRenameSession.Target, isRecentRow: Bool = false) {
        guard let outlineView else { return }
        endRename(commit: false)

        let nodeId: String
        let name: String
        switch target {
        case .table(let ref):
            nodeId = isRecentRow ? DatabaseTreeNode.recentTableId(ref) : tableNodeId(for: ref)
            name = ref.table.name
        case .container(let ref):
            nodeId = ref.kind == .schema
                ? DatabaseTreeNode.schemaId(database: ref.database ?? "", schema: ref.schema ?? "")
                : DatabaseTreeNode.databaseId(ref.database ?? "")
            name = ref.name
        case .folder(let folder):
            nodeId = DatabaseTreeNode.tableFolderId(folder.id)
            name = folder.name
        case .userType(let ref):
            nodeId = DatabaseTreeNode.userTypeId(ref)
            name = ref.type.name
        }

        let row = outlineView.row(forItem: nodeCache[nodeId])
        guard row >= 0 else { return }
        renameSession = DatabaseTreeRenameSession(
            target: target, nodeId: nodeId, originalName: name, pendingName: name
        )
        renameFocus = .selectingAll
        outlineView.scrollRowToVisible(row)
        // A row not laid out yet gets the editor from `viewFor` and the keyboard on its arrival.
        guard let cell: DatabaseTreeCellView = SidebarRenameEditor.mountedCell(atRow: row, in: outlineView) else { return }
        showRenameEditor(in: cell, in: outlineView)
    }

    internal func focusRenameEditor(onArrivalOf row: Int, in outlineView: NSOutlineView) {
        guard renameFocus != nil, let session = renameSession,
              (outlineView.item(atRow: row) as? DatabaseTreeNode)?.id == session.nodeId,
              let cell: DatabaseTreeCellView = SidebarRenameEditor.mountedCell(atRow: row, in: outlineView)
        else { return }
        showRenameEditor(in: cell, in: outlineView)
    }

    internal func placeRenameEditor(in cell: DatabaseTreeCellView, for node: DatabaseTreeNode) {
        let session = renameSession
        SidebarRenameEditor.place(
            in: cell,
            isRenamedRow: node.id == session?.nodeId,
            text: { session?.pendingName ?? session?.originalName ?? "" },
            delegate: self
        )
    }

    private func showRenameEditor(in cell: DatabaseTreeCellView, in outlineView: NSOutlineView) {
        guard let session = renameSession, let focus = renameFocus else { return }
        SidebarRenameEditor.place(
            in: cell,
            isRenamedRow: true,
            text: { session.pendingName ?? session.originalName },
            delegate: self
        )
        if SidebarRenameEditor.focus(cell.editor, in: outlineView, focus) {
            renameFocus = nil
        }
    }

    /// Applies any reload the edit held back once it is over, commit or not.
    internal func endRename(commit: Bool) {
        guard let session = renameSession else { return }
        renameSession = nil
        renameFocus = nil
        defer { applyDeferredReloadIfNeeded() }

        /// The field is the authority while it exists. `pendingName` is the fallback for a row that
        /// is no longer on screen, the only way there is no field left to ask.
        var typed = session.pendingName ?? session.originalName
        if let cell = renameCell(forNodeId: session.nodeId), cell.isRenaming {
            let wasEditing = cell.editor?.currentEditor() != nil
            typed = cell.endRename()
            if wasEditing {
                outlineView?.window?.makeFirstResponder(outlineView)
            }
        }

        guard commit,
              case .commit(let newName) = RenameNameDecision.decide(
                  typed: typed, original: session.originalName
              )
        else { return }

        switch session.target {
        case .table(let ref):
            mainCoordinator?.renameTable(ref, to: newName)
        case .container(let ref):
            mainCoordinator?.renameContainer(ref, to: newName)
        case .folder(let folder):
            renameFolder(folder, to: newName)
        case .userType(let ref):
            mainCoordinator?.renameUserType(ref, to: newName)
        }
    }

    /// A table has two possible rows: its own, and the partition row a PostgreSQL partition draws
    /// under its parent. Both resolve to the same reference, so the id comes from the row that is
    /// actually on screen rather than from whichever node the cache happens to hold.
    ///
    /// Presence in `nodeCache` is not enough. The cache outlives a reload, so a table attached as a
    /// partition keeps its old `.table` node there long after the tree stopped drawing it, and
    /// renaming through that id asks the outline for row -1 and silently does nothing.
    private func tableNodeId(for ref: DatabaseTreeTableRef) -> String {
        let tableId = DatabaseTreeNode.tableId(ref)
        let candidates = [nodeCache[tableId]].compactMap { $0 } + nodeCache.values.filter { node in
            guard case .partition = node.kind else { return false }
            return node.tableRef == ref
        }
        let mounted = candidates.first { (outlineView?.row(forItem: $0) ?? -1) >= 0 }
        return mounted?.id ?? candidates.first?.id ?? tableId
    }

    private func renameCell(forNodeId nodeId: String) -> DatabaseTreeCellView? {
        guard let outlineView, let node = nodeCache[nodeId] else { return nil }
        let row = outlineView.row(forItem: node)
        guard row >= 0 else { return nil }
        return outlineView.view(atColumn: 0, row: row, makeIfNecessary: false) as? DatabaseTreeCellView
    }
}
