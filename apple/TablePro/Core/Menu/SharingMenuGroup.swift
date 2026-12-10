import AppKit

// Share links live on tablepro.app, and only a team member who writes a library can publish to it; with neither, File > Share and its separator hide.
@MainActor
internal enum SharingMenuGroup {
    internal static let identifier = NSUserInterfaceItemIdentifier("file.share")
    internal static let separatorIdentifier = NSUserInterfaceItemIdentifier("file.share.separator")
    internal static let teamSeparatorIdentifier = NSUserInterfaceItemIdentifier("file.share.teamSeparator")

    internal static let linkActions: Set<Selector> = [
        #selector(MainSplitViewController.shareQuery(_:)),
        #selector(MainSplitViewController.shareQueryResult(_:)),
        #selector(AppDelegate.manageSharedLinks(_:))
    ]

    internal static func update(in fileMenu: NSMenu) {
        apply(
            links: ShareAvailability.isAvailable,
            team: !TeamPublishMenuDelegate.writableTeams().isEmpty,
            in: fileMenu
        )
    }

    internal static func apply(links: Bool, team: Bool, in fileMenu: NSMenu) {
        for item in fileMenu.items where item.identifier == identifier || item.identifier == separatorIdentifier {
            setHidden(!(links || team), item)
        }
        guard let share = fileMenu.items.first(where: { $0.identifier == identifier })?.submenu else { return }
        for item in share.items {
            if item.identifier == teamSeparatorIdentifier {
                setHidden(!(links && team), item)
            } else if item.identifier == TeamPublishMenuGroup.identifier {
                setHidden(!team, item)
            } else if item.action.map(linkActions.contains) == true {
                setHidden(!links, item)
            }
        }
    }

    // Runs on every modified keystroke, and an unchanged write still re-lays out an open menu.
    private static func setHidden(_ hidden: Bool, _ item: NSMenuItem) {
        if item.isHidden != hidden {
            item.isHidden = hidden
        }
    }
}
