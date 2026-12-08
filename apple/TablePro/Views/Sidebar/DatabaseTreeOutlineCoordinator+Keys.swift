import AppKit

extension DatabaseTreeOutlineCoordinator {
    private var focusedNode: DatabaseTreeNode? {
        guard let outlineView, outlineView.selectedRow >= 0 else { return nil }
        return outlineView.item(atRow: outlineView.selectedRow) as? DatabaseTreeNode
    }

    // Command-Delete runs the Drop item of the row's own menu, so the key and the menu agree on what may be dropped.
    internal var keyboardDropCommand: SidebarMenuCommand? {
        guard let node = focusedNode else { return nil }
        let sections = DatabaseTreeMenuSpec.sections(for: menuContext(for: node))
        return sections.lazy.flatMap(\.items).compactMap(Self.dropCommand(in:)).first
    }

    internal func performKeyboardDrop() {
        guard let command = keyboardDropCommand else {
            NSSound.beep()
            return
        }
        perform(command)
    }

    // Plain Delete takes a row out of Favorites or Recent; an object row is in no list it could leave.
    internal var keyboardRemoveCommand: SidebarMenuCommand? {
        switch focusedNode?.kind {
        case .favoriteTable(let ref): .toggleFavorite(ref)
        case .recentTable(let ref): .removeRecent(ref)
        default: nil
        }
    }

    private static func dropCommand(in item: DatabaseTreeMenuItem) -> SidebarMenuCommand? {
        switch item {
        case .command(let entry):
            switch entry.command {
            case .dropTables, .dropUserType: entry.command
            default: nil
            }
        case .submenu(_, let sections):
            sections.lazy.flatMap(\.items).compactMap(dropCommand(in:)).first
        }
    }
}
