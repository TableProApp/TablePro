import AppKit
@testable import TablePro
import Testing

@MainActor
struct ActivityScopeMenuFavoritesTests {
    private let connectionId = UUID()
    private let action = NSSelectorFromString("useDatabase:")

    private func entry(_ database: String, _ environment: FavoriteDatabaseEnvironment) -> FavoriteDatabaseEntry {
        FavoriteDatabaseEntry(connectionId: connectionId, database: database, environment: environment)
    }

    private func titles(_ menu: NSMenu) -> [String] {
        menu.items.filter { !$0.isSeparatorItem }.map { $0.title }
    }

    @Test("Favorite databases head the menu under one header per environment, the browsed one checked")
    func oneHeaderPerEnvironment() throws {
        let menu = NSMenu()
        ActivityScopeMenu.addFavorites(
            [entry("shop", .production), entry("shop_dev", .development)],
            current: "shop",
            action: action,
            to: menu
        )

        let listed = titles(menu)
        let production = String(format: String(localized: "Favorites: %@"), FavoriteDatabaseEnvironment.production.title)
        let development = String(format: String(localized: "Favorites: %@"), FavoriteDatabaseEnvironment.development.title)
        let productionHeader = try #require(listed.firstIndex(of: production))
        let developmentHeader = try #require(listed.firstIndex(of: development))
        #expect(listed[productionHeader + 1] == "shop")
        #expect(listed[developmentHeader + 1] == "shop_dev")
        #expect(menu.items.first { $0.title == "shop" }?.state == .on)
        #expect(menu.items.first { $0.title == "shop_dev" }?.state == .off)
    }

    @Test("Favorites with no environment share one plain Favorites header")
    func unassignedFavoritesHaveOnePlainHeader() {
        let menu = NSMenu()
        ActivityScopeMenu.addFavorites(
            [entry("analytics", .unassigned), entry("billing", .unassigned)],
            current: nil,
            action: action,
            to: menu
        )

        let listed = titles(menu)
        #expect(listed.first == String(localized: "Favorites"))
        #expect(Set(listed.dropFirst()) == ["analytics", "billing"])
    }

    @Test("No favorites adds nothing")
    func noFavoritesAddsNothing() {
        let menu = NSMenu()
        ActivityScopeMenu.addFavorites([], current: nil, action: action, to: menu)
        #expect(menu.items.isEmpty)
    }
}
