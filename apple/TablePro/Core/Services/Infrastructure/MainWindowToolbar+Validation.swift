//
//  MainWindowToolbar+Validation.swift
//  TablePro
//

import AppKit

extension MainWindowToolbar: NSToolbarItemValidation {
    // `.connecting` counts: the health monitor writes it on every reconnect attempt while the tabs and rows stay on
    // screen, and dimming the toolbar for a backoff would dim it for a blip that repairs itself.
    static func hasLiveSession(_ state: ToolbarConnectionState) -> Bool {
        switch state {
        case .connected, .connecting:
            return true
        case .disconnected, .error:
            return false
        }
    }

    func validateToolbarItem(_ item: NSToolbarItem) -> Bool {
        answers(item.itemIdentifier)
    }

    // Support TablePro belongs to the account, not the connection.
    func answers(_ identifier: NSToolbarItem.Identifier) -> Bool {
        if identifier == Self.supportTablePro {
            return showsSupportItem
        }
        return ToolbarContextResolver.isEnabled(identifier, context: validationContext())
    }
}

// Brackets each validation pass so it is answered from one context. Measured on macOS 27, AppKit's own passes go through
// `validateVisibleItems()` too, and no delegate callback marks either edge of a pass.
@MainActor
internal final class ContextValidatedToolbar: NSToolbar {
    override internal func validateVisibleItems() {
        guard let owner = delegate as? MainWindowToolbar else {
            super.validateVisibleItems()
            return
        }
        owner.withinValidationPass { super.validateVisibleItems() }
    }
}

// AppKit validates an overflow entry as a menu item, which `validateToolbarItem(_:)` never sees. The mapping comes from
// the factory that built the item, so it cannot fall behind the items. The activity area's and view switcher's menus
// are not here: their entries resolve through the responder chain or target their own item.
extension MainWindowToolbar: NSMenuItemValidation {
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        guard let itemIdentifier = itemIdentifier(forMenuFormAction: menuItem.action) else { return true }
        return answers(itemIdentifier)
    }
}
