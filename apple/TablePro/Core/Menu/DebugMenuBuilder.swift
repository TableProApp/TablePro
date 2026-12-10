import AppKit

// Built only while the Routine Debugger module is on. Items dim rather than hide when no debug tab is in front.
@MainActor
enum DebugMenuBuilder {
    static let identifier = NSUserInterfaceItemIdentifier("menu.debug")

    static var title: String {
        String(localized: "Debug")
    }

    static func build(keyboard: KeyboardSettings) -> NSMenuItem {
        let menu = MenuItemFactory.menu(title, items: [
            MenuItemFactory.item(
                String(localized: "Debug Routine…"),
                action: #selector(MainSplitViewController.chooseRoutineToDebug(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .debugContinue,
                action: #selector(MainSplitViewController.debugContinue(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .debugStepOver,
                action: #selector(MainSplitViewController.debugStepOver(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .debugStepInto,
                action: #selector(MainSplitViewController.debugStepInto(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .debugStepOut,
                action: #selector(MainSplitViewController.debugStepOut(_:)),
                keyboard: keyboard
            ),
            // No default: Command-Period is Query > Stop. Not "Stop" either, which Query > Stop already titles.
            MenuItemFactory.item(
                String(localized: "Stop Debugging"),
                action: #selector(MainSplitViewController.debugStop(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .toggleBreakpoint,
                action: #selector(MainSplitViewController.toggleBreakpoint(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "Remove All Breakpoints"),
                action: #selector(MainSplitViewController.removeAllBreakpoints(_:))
            )
        ])
        menu.identifier = identifier
        return menu
    }
}
