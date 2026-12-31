//
//  FavoritesOutlineCoordinator.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProUtilities

@MainActor
internal final class FavoritesOutlineCoordinator<Row: View>: NSObject, NSOutlineViewDataSource,
    NSOutlineViewDelegate, NSTextFieldDelegate, NSMenuDelegate, FavoritesOutlineKeyHandling {
    private static var cellIdentifier: NSUserInterfaceItemIdentifier {
        NSUserInterfaceItemIdentifier("FavoritesOutlineCell")
    }

    internal private(set) var owner: FavoritesOutlineView<Row>
    internal weak var outlineView: NSOutlineView?
    internal var renameSession: FavoritesRenameSession?
    // Set while the rename's row has no view in the window yet; the row's arrival gives its editor the keyboard.
    internal var renameFocus: SidebarRenameFocus?
    // Set while a reload takes the keyboard from the editor, so that end of editing commits nothing.
    internal var isSuspendingRename = false

    // Keyed by id and mutated in place, never rebuilt, so `NSOutlineView` keeps each row's identity over a reload.
    private var nodeCache: [String: FavoritesOutlineNode] = [:]
    private var childrenCache: [String: [FavoritesOutlineNode]] = [:]
    private var isSyncingSelection = false
    private var isReloading = false
    private var isApplyingExpansion = false
    private var lastInputFingerprint = ""

    internal init(owner: FavoritesOutlineView<Row>) {
        self.owner = owner
        super.init()
    }

    internal func attach(outlineView: NSOutlineView) {
        self.outlineView = outlineView
        lastInputFingerprint = Self.fingerprint(of: owner.input)
        reload()
    }

    internal func update(owner: FavoritesOutlineView<Row>) {
        self.owner = owner
        let fingerprint = Self.fingerprint(of: owner.input)
        if fingerprint != lastInputFingerprint {
            lastInputFingerprint = fingerprint
            reload()
        } else {
            refreshVisibleRows()
        }
        applySelection()
        applyRenameState()
    }

    // Rebuilding on every SwiftUI pass would drop the hosted views on each keystroke, so the outline reloads only when
    // its rows or their nesting changed. Moving a query into a folder can leave the ids in the same order, hence the depth.
    private static func fingerprint(of input: FavoritesOutlineInput) -> String {
        var parts: [String] = [input.activeDatabase ?? "", input.isNarrowingDatabases ? "filtering" : ""]
        parts += input.databaseGroups.flatMap { group in
            ["environment|\(group.environment.rawValue)"]
                + group.entries.map { "\(group.environment.rawValue)|\($0.id)" }
        }
        parts += input.tables.map(\.id)
        parts += input.queryNodes.flatMap { Self.identifiers(of: $0, depth: 0) }
        parts.append(input.showsEmptyQueries ? "queries" : "")
        parts += input.teamSections.flatMap { section in
            ["team|\(section.teamID)|\(section.title)"] + section.nodes.flatMap { Self.identifiers(of: $0, depth: 0) }
        }
        return parts.joined(separator: "\u{1}")
    }

    private static func identifiers(of node: FavoriteNode, depth: Int) -> [String] {
        ["\(depth)|\(node.id)"] + (node.children ?? []).flatMap { Self.identifiers(of: $0, depth: depth + 1) }
    }

    private static func identifiers(of node: TeamLibraryNode, depth: Int) -> [String] {
        ["\(depth)|\(node.id)"] + node.children.flatMap { Self.identifiers(of: $0, depth: depth + 1) }
    }

    private func reload() {
        guard let outlineView else { return }
        let selected = selectedNodes().map(\.id)
        isReloading = true
        suspendRenameForReload()
        childrenCache.removeAll()
        outlineView.reloadData()
        applyExpansion()
        if selected.count > 1 {
            let rows = selected.compactMap { nodeCache[$0] }.map { outlineView.row(forItem: $0) }.filter { $0 >= 0 }
            outlineView.selectRowIndexes(IndexSet(rows), byExtendingSelection: false)
        }
        applySelection()
        restoreRenameAfterReload()
        isReloading = false
    }

    // The rows are the same, but a rename or an edit keeps every id, so the cached nodes are read from the input again.
    private func refreshVisibleRows() {
        guard let outlineView else { return }
        refreshNodePayloads()
        for row in 0..<outlineView.numberOfRows {
            guard let node = outlineView.item(atRow: row) as? FavoritesOutlineNode,
                  let cell = outlineView.view(atColumn: 0, row: row, makeIfNecessary: false)
                    as? FavoritesOutlineCellView<Row> else { continue }
            cell.update(rootView: owner.row(node))
        }
    }

    private func refreshNodePayloads() {
        childrenCache.removeAll()
        refreshNodePayloads(of: children(of: nil))
    }

    private func refreshNodePayloads(of nodes: [FavoritesOutlineNode]) {
        for node in nodes where node.isExpandable {
            refreshNodePayloads(of: children(of: node))
        }
    }

    private func node(id: String, kind: FavoritesOutlineNode.Kind) -> FavoritesOutlineNode {
        if let existing = nodeCache[id] {
            existing.kind = kind
            return existing
        }
        let created = FavoritesOutlineNode(id: id, kind: kind)
        nodeCache[id] = created
        return created
    }

    private func children(of parent: FavoritesOutlineNode?) -> [FavoritesOutlineNode] {
        let key = parent?.id ?? ""
        if let cached = childrenCache[key] { return cached }
        let built = build(children: parent)
        childrenCache[key] = built
        return built
    }

    private func build(children parent: FavoritesOutlineNode?) -> [FavoritesOutlineNode] {
        guard let parent else { return rootNodes() }
        switch parent.kind {
        case .databaseEnvironment(let group):
            return group.entries.map { entry in
                node(id: FavoritesOutlineNode.databaseId(entry), kind: .database(entry))
            }
        case .query(let favoriteNode):
            guard let kids = favoriteNode.children else { return [] }
            return kids.map { node(id: $0.id, kind: .query($0)) }
        case .team(let teamNode):
            return teamNode.children.map { node(id: $0.id, kind: .team($0)) }
        case .header, .database, .table:
            return []
        }
    }

    private func rootNodes() -> [FavoritesOutlineNode] {
        var nodes: [FavoritesOutlineNode] = []
        if !owner.input.databaseGroups.isEmpty {
            nodes.append(node(
                id: FavoritesOutlineNode.databasesHeaderId,
                kind: .header(owner.input.databaseEntityNamePlural)
            ))
            nodes += owner.input.databaseGroups.map { group in
                node(
                    id: FavoritesOutlineNode.databaseEnvironmentId(group.environment),
                    kind: .databaseEnvironment(group)
                )
            }
        }
        if !owner.input.tables.isEmpty {
            nodes.append(node(id: FavoritesOutlineNode.tablesHeaderId, kind: .header(String(localized: "Tables"))))
            nodes += owner.input.tables.map { row in
                node(id: row.id, kind: .table(row))
            }
        }
        let teams = owner.input.teamSections
        if !owner.input.queryNodes.isEmpty || owner.input.showsEmptyQueries {
            let title = teams.isEmpty ? String(localized: "Queries") : String(localized: "My Queries")
            nodes.append(node(id: FavoritesOutlineNode.queriesHeaderId, kind: .header(title)))
            nodes += owner.input.queryNodes.map { node(id: $0.id, kind: .query($0)) }
        }
        for section in teams {
            nodes.append(node(id: FavoritesOutlineNode.teamHeaderId(section.teamID), kind: .header(section.title)))
            nodes += section.nodes.map { node(id: $0.id, kind: .team($0)) }
        }
        return nodes
    }

    // MARK: - Expansion

    private func applyExpansion() {
        guard let outlineView else { return }
        isApplyingExpansion = true
        defer { isApplyingExpansion = false }
        applyExpansion(to: children(of: nil), in: outlineView)
    }

    private func applyExpansion(to nodes: [FavoritesOutlineNode], in outlineView: NSOutlineView) {
        for node in nodes where node.isExpandable {
            let shouldExpand: Bool
            switch node.kind {
            case .databaseEnvironment(let group):
                shouldExpand = owner.input.isNarrowingDatabases || FavoritesExpansion
                    .isDatabaseEnvironmentExpanded(group.environment, connectionId: owner.input.connectionId)
            case .query(let favoriteNode):
                shouldExpand = FavoritesExpansion.isExpanded(
                    favoriteNode,
                    connectionId: owner.input.connectionId
                )
            case .team(let teamNode):
                shouldExpand = FavoritesExpansion.isExpanded(teamNode, connectionId: owner.input.connectionId)
            case .header, .database, .table:
                shouldExpand = false
            }
            if shouldExpand {
                outlineView.expandItem(node)
                applyExpansion(to: children(of: node), in: outlineView)
            } else {
                outlineView.collapseItem(node)
            }
        }
    }

    internal func outlineViewItemDidExpand(_ notification: Notification) {
        recordExpansion(from: notification, expanded: true)
    }

    internal func outlineViewItemDidCollapse(_ notification: Notification) {
        recordExpansion(from: notification, expanded: false)
    }

    private func recordExpansion(from notification: Notification, expanded: Bool) {
        guard !isApplyingExpansion,
              let node = notification.userInfo?["NSObject"] as? FavoritesOutlineNode else { return }
        switch node.kind {
        case .databaseEnvironment(let group):
            guard !owner.input.isNarrowingDatabases else { return }
            FavoritesExpansion.setDatabaseEnvironmentExpanded(
                group.environment,
                expanded: expanded,
                connectionId: owner.input.connectionId
            )
        case .query(let favoriteNode):
            FavoritesExpansion.setExpanded(
                favoriteNode,
                expanded: expanded,
                connectionId: owner.input.connectionId
            )
        case .team(let teamNode):
            FavoritesExpansion.setExpanded(teamNode, expanded: expanded, connectionId: owner.input.connectionId)
        case .header, .database, .table:
            break
        }
    }

    // MARK: - Selection

    private func applySelection() {
        guard let outlineView else { return }
        guard let selection = owner.selection else {
            guard !outlineView.selectedRowIndexes.isEmpty else { return }
            isSyncingSelection = true
            outlineView.deselectAll(nil)
            isSyncingSelection = false
            return
        }
        let targetId = FavoritesOutlineSelection.nodeId(for: selection)
        guard let node = nodeCache[targetId] else { return }
        let row = outlineView.row(forItem: node)
        guard row >= 0, !outlineView.selectedRowIndexes.contains(row) else { return }
        isSyncingSelection = true
        outlineView.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        isSyncingSelection = false
        outlineView.scrollRowToVisible(row)
    }

    internal func outlineViewSelectionDidChange(_ notification: Notification) {
        guard !isSyncingSelection, !isReloading, let outlineView else { return }
        if outlineView.selectedRowIndexes.count > 1, let held = owner.selection,
           let node = nodeCache[FavoritesOutlineSelection.nodeId(for: held)],
           outlineView.selectedRowIndexes.contains(outlineView.row(forItem: node)) {
            return
        }
        guard let node = outlineView.item(atRow: outlineView.selectedRow) as? FavoritesOutlineNode else {
            owner.selection = nil
            return
        }
        owner.selection = FavoritesOutlineSelection.selection(for: node.kind)
    }

    // MARK: - Actions

    @objc internal func handleDoubleClick() {
        guard let outlineView, outlineView.clickedRow >= 0,
              let node = outlineView.item(atRow: outlineView.clickedRow) as? FavoritesOutlineNode else { return }
        if node.isExpandable {
            if outlineView.isItemExpanded(node) {
                outlineView.collapseItem(node)
            } else {
                outlineView.expandItem(node)
            }
            return
        }
        commitPrimaryAction(for: node)
    }

    internal func performPrimaryAction() {
        guard let node = selectedNode() else { return }
        commitPrimaryAction(for: node)
    }

    @discardableResult
    internal func focusFromSearch(hasQuery: Bool) -> Bool {
        guard let outlineView, let window = outlineView.window else { return false }
        let targetRow: Int?
        if hasQuery {
            isApplyingExpansion = true
            expandMatchingFolders(in: children(of: nil), outlineView: outlineView)
            isApplyingExpansion = false
            targetRow = firstRow(in: outlineView) {
                FavoritesOutlineSelection.isSelectable($0.kind) && !$0.isExpandable
            } ?? firstRow(in: outlineView) {
                FavoritesOutlineSelection.isSelectable($0.kind)
            }
        } else if outlineView.selectedRowIndexes.isEmpty {
            targetRow = firstRow(in: outlineView) {
                FavoritesOutlineSelection.isSelectable($0.kind)
            }
        } else {
            targetRow = nil
        }
        if hasQuery, targetRow == nil { return false }
        guard window.makeFirstResponder(outlineView) else { return false }
        if let targetRow {
            isSyncingSelection = true
            outlineView.selectRowIndexes(IndexSet(integer: targetRow), byExtendingSelection: false)
            isSyncingSelection = false
            outlineView.scrollRowToVisible(targetRow)
            owner.selection = (outlineView.item(atRow: targetRow) as? FavoritesOutlineNode)
                .flatMap { FavoritesOutlineSelection.selection(for: $0.kind) }
        }
        return true
    }

    private func expandMatchingFolders(in nodes: [FavoritesOutlineNode], outlineView: NSOutlineView) {
        for node in nodes where node.isExpandable {
            let kids = children(of: node)
            guard !kids.isEmpty else { continue }
            outlineView.expandItem(node)
            expandMatchingFolders(in: kids, outlineView: outlineView)
        }
    }

    private func firstRow(in outlineView: NSOutlineView, where matches: (FavoritesOutlineNode) -> Bool) -> Int? {
        (0..<outlineView.numberOfRows).first { row in
            (outlineView.item(atRow: row) as? FavoritesOutlineNode).map(matches) ?? false
        }
    }

    private func commitPrimaryAction(for node: FavoritesOutlineNode) {
        guard FavoritesOutlineSelection.isSelectable(node.kind) else { return }
        owner.actions.primaryAction(node.kind)
    }

    internal func performDelete() {
        guard let node = selectedNode() else {
            let favorites = FavoritesMenuSpec.favorites(in: selectedNodes().map(\.kind))
            if !favorites.isEmpty {
                owner.actions.performMenuCommand(.deleteFavorites(favorites))
            }
            return
        }
        owner.actions.deleteSelection(node.kind)
    }

    internal var selectedFilePath: FavoriteFilePath? {
        guard case .query(let favoriteNode) = selectedNode()?.kind else { return nil }
        return favoriteNode.content.filePath
    }

    internal var selectedShareCommand: FavoritesMenuCommand? {
        guard case .query(let favoriteNode) = selectedNode()?.kind else { return nil }
        if let favorite = favoriteNode.asFavorite {
            return .shareFavorite(favorite)
        }
        return favoriteNode.asLinkedFavorite.map(FavoritesMenuCommand.shareLinkedFavorite)
    }

    internal func performMenuCommand(_ command: FavoritesMenuCommand) {
        guard case .moveQueries(let request) = command else {
            owner.actions.performMenuCommand(command)
            return
        }
        move(request)
    }

    // Edit > Undo reaches the move through the list, and a right-click leaves the keyboard where it was.
    private func move(_ request: QueryMoveRequest) {
        guard let outlineView else { return }
        outlineView.window?.makeFirstResponder(outlineView)
        owner.actions.moveQueries(request, outlineView.undoManager, outlineView.window)
    }

    internal func command(for action: SavedQueryAction) -> FavoritesMenuCommand? {
        let nodes = selectedNodes()
        guard !nodes.isEmpty else { return nil }
        return FavoritesMenuSpec.command(for: action, in: menuContext(for: nodes))
    }

    private func selectedNode() -> FavoritesOutlineNode? {
        let nodes = selectedNodes()
        return nodes.count == 1 ? nodes.first : nil
    }

    private func selectedNodes() -> [FavoritesOutlineNode] {
        guard let outlineView else { return [] }
        return outlineView.selectedRowIndexes.compactMap { outlineView.item(atRow: $0) as? FavoritesOutlineNode }
    }

    // A clicked row outside the selection stands alone, as AppKit highlights it.
    private func clickedNodes() -> [FavoritesOutlineNode] {
        guard let outlineView, outlineView.clickedRow >= 0,
              let clicked = outlineView.item(atRow: outlineView.clickedRow) as? FavoritesOutlineNode else { return [] }
        return outlineView.selectedRowIndexes.contains(outlineView.clickedRow) ? selectedNodes() : [clicked]
    }

    // MARK: - NSMenuDelegate

    internal func menuNeedsUpdate(_ menu: NSMenu) {
        SidebarMenuBuilder.fill(
            menu,
            with: FavoritesMenuSpec.sections(for: menuContext(for: clickedNodes())),
            target: self,
            action: #selector(performFavoritesMenuCommand(_:))
        )
    }

    internal func fillActionsMenu(_ menu: NSMenu) {
        SidebarMenuBuilder.fill(
            menu,
            with: FavoritesMenuSpec.actionSections(for: menuContext(for: selectedNodes())),
            target: self,
            action: #selector(performFavoritesMenuCommand(_:)),
            showsShortcuts: false
        )
    }

    private func menuContext(for nodes: [FavoritesOutlineNode]) -> FavoritesMenuContext {
        FavoritesMenuContext(
            clicked: nodes.count == 1 ? nodes.first?.kind : nil,
            selected: nodes.map(\.kind),
            allFolders: owner.input.allFolders,
            teamLibraryTeams: owner.input.teamLibraryTeams,
            hasTeamLibraryConflicts: owner.input.hasTeamLibraryConflicts,
            databaseEntityName: owner.input.databaseEntityName,
            activeDatabase: owner.input.activeDatabase,
            linkedFileGitStates: owner.input.linkedFileGitStates,
            linkedFolderGitStates: owner.input.linkedFolderGitStates,
            sharesLinks: ShareAvailability.isAvailable,
            moveRules: owner.input.moveRules
        )
    }

    @objc
    internal func performFavoritesMenuCommand(_ sender: NSMenuItem) {
        guard let box = sender.representedObject as? SidebarMenuCommandBox<FavoritesMenuCommand> else { return }
        performMenuCommand(box.command)
    }

    // MARK: - NSTextFieldDelegate

    // Here, not in `+Rename`: a generic class can't adopt an `@objc` protocol from an extension.
    internal func controlTextDidChange(_ obj: Notification) {
        guard let field = obj.object as? NSTextField else { return }
        renameSession?.pendingName = field.stringValue
    }

    internal func controlTextDidEndEditing(_ obj: Notification) {
        guard renameSession != nil, !isSuspendingRename else { return }
        endRename(commit: true)
    }

    internal func control(
        _ control: NSControl,
        textView: NSTextView,
        doCommandBy selector: Selector
    ) -> Bool {
        if selector == #selector(NSResponder.insertNewline(_:)) {
            endRename(commit: true)
            return true
        }
        if selector == #selector(NSResponder.cancelOperation(_:)) {
            // Posts no `controlTextDidEndEditing`, so the cancel doesn't come back as a commit.
            (control as? NSTextField)?.abortEditing()
            endRename(commit: false)
            return true
        }
        return false
    }

    internal func node(forId id: String) -> FavoritesOutlineNode? {
        nodeCache[id]
    }

    internal func visibleNodeIds() -> [String] {
        guard let outlineView else { return [] }
        return (0..<outlineView.numberOfRows).compactMap {
            (outlineView.item(atRow: $0) as? FavoritesOutlineNode)?.id
        }
    }

    // MARK: - Data source

    internal func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        children(of: item as? FavoritesOutlineNode).count
    }

    internal func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        children(of: item as? FavoritesOutlineNode)[index]
    }

    internal func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
        (item as? FavoritesOutlineNode)?.isExpandable ?? false
    }

    internal func outlineView(_ outlineView: NSOutlineView, viewFor column: NSTableColumn?, item: Any) -> NSView? {
        guard let node = item as? FavoritesOutlineNode else { return nil }
        let cell = outlineView.makeView(withIdentifier: Self.cellIdentifier, owner: self)
            as? FavoritesOutlineCellView<Row> ?? makeCell()
        cell.update(rootView: owner.row(node))
        SidebarRenameEditor.place(
            in: cell,
            isRenamedRow: node.id == renameSession?.nodeId,
            text: { renameSession?.pendingName ?? "" },
            delegate: self
        )
        return cell
    }

    internal func outlineView(_ outlineView: NSOutlineView, didAdd rowView: NSTableRowView, forRow row: Int) {
        focusRenameEditor(onArrivalOf: row, in: outlineView)
    }

    internal func outlineView(_ outlineView: NSOutlineView, shouldSelectItem item: Any) -> Bool {
        guard let node = item as? FavoritesOutlineNode else { return false }
        return FavoritesOutlineSelection.isSelectable(node.kind)
    }

    internal func outlineView(_ outlineView: NSOutlineView, isGroupItem item: Any) -> Bool {
        (item as? FavoritesOutlineNode)?.isGroupRow ?? false
    }

    internal func outlineView(
        _ outlineView: NSOutlineView,
        typeSelectStringFor tableColumn: NSTableColumn?,
        item: Any
    ) -> String? {
        guard let node = item as? FavoritesOutlineNode else { return nil }
        return FavoritesOutlineSelection.matchString(for: node.kind)
    }

    // MARK: - Drag and drop

    // The SQL goes to an editor or another app; the token names the row for a drop in this list.
    internal func outlineView(_ outlineView: NSOutlineView, pasteboardWriterForItem item: Any) -> NSPasteboardWriting? {
        guard renameSession == nil, let node = item as? FavoritesOutlineNode else { return nil }
        let pasteboardItem = NSPasteboardItem()
        switch node.kind {
        case .query(let favoriteNode):
            switch favoriteNode.content {
            case .favorite(let favorite):
                pasteboardItem.setString(favorite.query, forType: .string)
            case .linkedFavorite(let linked):
                guard let loaded = FileTextLoader.load(linked.fileURL) else { return nil }
                pasteboardItem.setString(loaded.content, forType: .string)
                return pasteboardItem
            case .folder:
                break
            case .linkedFolder, .linkedSubfolder:
                return nil
            }
        case .team(let teamNode):
            if let query = teamNode.query {
                pasteboardItem.setString(query.query, forType: .string)
            }
        case .header, .databaseEnvironment, .database, .table:
            return nil
        }
        pasteboardItem.setString(node.id, forType: .tableProSavedQuery)
        return pasteboardItem
    }

    internal func outlineView(
        _ outlineView: NSOutlineView,
        validateDrop info: NSDraggingInfo,
        proposedItem item: Any?,
        proposedChildIndex index: Int
    ) -> NSDragOperation {
        guard let drop = resolveDrop(info, proposedItem: item, index: index) else { return [] }
        outlineView.setDropItem(drop.node, dropChildIndex: NSOutlineViewDropOnItemIndex)
        return .move
    }

    internal func outlineView(
        _ outlineView: NSOutlineView,
        acceptDrop info: NSDraggingInfo,
        item: Any?,
        childIndex index: Int
    ) -> Bool {
        guard let drop = resolveDrop(info, proposedItem: item, index: index) else { return false }
        move(drop.request)
        return true
    }

    private func resolveDrop(
        _ info: NSDraggingInfo,
        proposedItem: Any?,
        index: Int
    ) -> (node: FavoritesOutlineNode, request: QueryMoveRequest)? {
        guard let outlineView, info.draggingSource as? NSOutlineView === outlineView else { return nil }
        let items = info.draggingPasteboard.pasteboardItems ?? []
        let dragged = items.compactMap { $0.string(forType: .tableProSavedQuery) }.compactMap { nodeCache[$0] }
        // A linked file in the drag carries no token, and refuses the drop whole.
        guard dragged.count == items.count, let selection = QueryMoveSelection(dragged.map(\.kind)) else { return nil }
        // Between two top level rows, the row above says which section it is.
        let roots = children(of: nil)
        let above = index > 0 && index <= roots.count ? roots[index - 1] : nil
        guard let proposed = proposedItem as? FavoritesOutlineNode ?? above,
              let holder = dropHolder(of: proposed),
              let target = dropTarget(of: holder),
              let request = QueryMoveDropResolver.resolve(selection, on: target, rules: owner.input.moveRules) else { return nil }
        guard request.toFolder == target.folderID else {
            return nodeCache[FavoritesOutlineNode.queriesHeaderId].map { ($0, request) }
        }
        return (holder, request)
    }

    // A row stands for the folder or the section that holds it.
    private func dropHolder(of node: FavoritesOutlineNode) -> FavoritesOutlineNode? {
        switch node.kind {
        case .header:
            return node
        case .query(let favoriteNode):
            if case .folder = favoriteNode.content { return node }
            return (outlineView?.parent(forItem: node) as? FavoritesOutlineNode).flatMap { dropHolder(of: $0) }
                ?? nodeCache[FavoritesOutlineNode.queriesHeaderId]
        case .team(let teamNode):
            if teamNode.isFolder { return node }
            return outlineView?.parent(forItem: node) as? FavoritesOutlineNode
                ?? nodeCache[FavoritesOutlineNode.teamHeaderId(teamNode.teamID)]
        case .databaseEnvironment, .database, .table:
            return nil
        }
    }

    private func dropTarget(of node: FavoritesOutlineNode) -> QueryMoveDropResolver.Target? {
        switch node.kind {
        case .header:
            if node.id == FavoritesOutlineNode.queriesHeaderId {
                return QueryMoveDropResolver.Target(place: .myQueries, folderID: nil)
            }
            return owner.input.teamSections
                .first { FavoritesOutlineNode.teamHeaderId($0.teamID) == node.id }
                .map { QueryMoveDropResolver.Target(place: .team($0.teamID), folderID: nil) }
        case .query(let favoriteNode):
            guard case .folder(let folder) = favoriteNode.content else { return nil }
            return QueryMoveDropResolver.Target(
                place: .myQueries,
                folderID: TeamLibraryID.of(folder.id),
                folderConnectionID: folder.connectionId.map(TeamLibraryID.of)
            )
        case .team(let teamNode):
            return QueryMoveDropResolver.Target(place: .team(teamNode.teamID), folderID: teamNode.key.id)
        case .databaseEnvironment, .database, .table:
            return nil
        }
    }

    private func makeCell() -> FavoritesOutlineCellView<Row> {
        let cell = FavoritesOutlineCellView<Row>()
        cell.identifier = Self.cellIdentifier
        return cell
    }
}
