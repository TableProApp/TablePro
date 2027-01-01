//
//  SavedQueryMenuDelegate.swift
//  TablePro
//

import AppKit

internal final class SavedQueryDestination: NSObject {
    let place: QueryPlace

    init(_ place: QueryPlace) {
        self.place = place
    }
}

// Query > Saved Query: what the sidebar's menu does to the selected rows. The menu bar dims what can't run, so every
// team this account writes is listed.
@MainActor
internal final class SavedQueryMenuDelegate: NSObject, NSMenuDelegate {
    private let teams: @MainActor () -> [TeamLibraryTeam]

    internal init(teams: @escaping @MainActor () -> [TeamLibraryTeam] = TeamPublishMenuDelegate.writableTeams) {
        self.teams = teams
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.items = [
            MenuItemFactory.item(String(localized: "Edit…"), action: #selector(FavoritesNSOutlineView.editSavedQuery(_:))),
            MenuItemFactory.item(
                String(localized: "Show History"),
                action: #selector(FavoritesNSOutlineView.showSavedQueryHistory(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Copy to My Queries"),
                action: #selector(FavoritesNSOutlineView.copyToMyQueries(_:))
            ),
            MenuItemFactory.separator,
            Self.moveItem(to: .myQueries, name: String(localized: "My Queries"))
        ] + teams().map { Self.moveItem(to: .team($0.id), name: $0.name) } + [
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Show Move Status…"),
                action: #selector(FavoritesNSOutlineView.showMoveStatus(_:))
            ),
            MenuItemFactory.item(String(localized: "Cancel Move"), action: #selector(FavoritesNSOutlineView.cancelMove(_:)))
        ]
    }

    private static func moveItem(to place: QueryPlace, name: String) -> NSMenuItem {
        let item = MenuItemFactory.item(
            String(format: String(localized: "Move to %@"), name),
            action: #selector(FavoritesNSOutlineView.moveSavedQueries(_:))
        )
        item.representedObject = SavedQueryDestination(place)
        return item
    }

    func menuHasKeyEquivalent(
        _ menu: NSMenu,
        for event: NSEvent,
        target: AutoreleasingUnsafeMutablePointer<AnyObject?>,
        action: UnsafeMutablePointer<Selector?>
    ) -> Bool {
        false
    }
}
