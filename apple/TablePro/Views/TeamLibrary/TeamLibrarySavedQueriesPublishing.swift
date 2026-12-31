//
//  TeamLibrarySavedQueriesPublishing.swift
//  TablePro
//

import AppKit
import TableProFFI

// One publish of every saved query and folder for the Favorites menu and File > Publish Saved Queries to Team.
@MainActor
internal enum TeamLibrarySavedQueriesPublishing {
    static func publish(
        to teamID: String,
        through library: TeamLibrary = .shared,
        showConflicts: @escaping @MainActor () -> Void
    ) {
        let destination = library.destination(teamID)
        let team = library.writableTeams.first { $0.id == teamID }
        let vault = library.vaults.isEmpty ? nil : team?.name
        Task { @MainActor in
            await library.movesFinished()
            let moving = library.moves.leftOutOfPublish
            let count = await SQLFavoriteManager.shared.fetchFavorites()
                .count { !moving.contains(QueryItemKey(kind: .query, id: $0.id.uuidString)) }
            guard count > 0 else {
                TeamLibraryPublishNotice.shared.message = TeamLibraryPublishing.Message(
                    title: String(localized: "No Saved Queries to Publish"),
                    text: String(localized: "Save a query first, then publish it to the team."),
                    isError: false
                )
                return
            }
            guard await confirm(count: count, createsKeys: team?.createsKeys ?? false, vault: vault) else { return }
            let outcome: TeamLibraryPublishOutcome
            do throws(TeamLibraryPublishError) {
                outcome = .finished(try await library.publishSavedQueries(to: destination) {
                    SavedQueryList(
                        favorites: await SQLFavoriteManager.shared.fetchFavorites(),
                        folders: await SQLFavoriteManager.shared.fetchFolders()
                    )
                })
            } catch {
                outcome = .ended(by: error)
            }
            await TeamLibraryPublishing.present(outcome, showConflicts: showConflicts)
        }
    }

    private static func vaultMessage(_ vault: String, count: Int) -> String {
        let shown = count == 1
            ? String(format: String(localized: "Everyone in “%@” will see the name and SQL of 1 saved query."), vault)
            : String(format: String(localized: "Everyone in “%1$@” will see the names and SQL of %2$lld saved queries."), vault, Int64(count))
        return shown + " "
            + String(localized: "Queries you published to it from this Mac and deleted since are removed from the vault.")
    }

    private static func confirm(count: Int, createsKeys: Bool, vault: String?) async -> Bool {
        await AlertHelper.confirm(
            title: vault.map { String(format: String(localized: "Publish Saved Queries to “%@”?"), $0) }
                ?? String(localized: "Publish Saved Queries to Your Team?"),
            message: TeamLibraryPublishing.confirmation(
                vault.map {
                    vaultMessage($0, count: count)
                } ?? String.localizedStringWithFormat(
                    String(
                        localized: """
                            Your team will see the names and SQL of %d saved queries. Queries you published from this Mac and \
                            deleted since are removed from the team library.
                            """
                    ),
                    count
                ),
                createsKeys: createsKeys
            ),
            confirmButton: String(localized: "Publish"),
            window: nil
        )
    }
}

// File > Publish Saved Queries to Team, one row per team this account writes, filled when it opens.
@MainActor
internal final class TeamPublishMenuDelegate: NSObject, NSMenuDelegate {
    private let teams: @MainActor () -> [TeamLibraryTeam]

    internal init(teams: @escaping @MainActor () -> [TeamLibraryTeam] = TeamPublishMenuDelegate.writableTeams) {
        self.teams = teams
    }

    internal static func writableTeams() -> [TeamLibraryTeam] {
        guard FeatureAccess.shared.isAvailable(.teamLibrary) else { return [] }
        return TeamLibrary.shared.writableTeams
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        for team in teams() {
            let item = NSMenuItem(
                title: String(format: String(localized: "%@…"), team.name),
                action: #selector(AppDelegate.publishSavedQueriesToTeam(_:)),
                keyEquivalent: ""
            )
            item.representedObject = team.id
            menu.addItem(item)
        }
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

@MainActor
internal enum TeamPublishMenuGroup {
    internal static let identifier = NSUserInterfaceItemIdentifier("file.teamLibrary.publishSavedQueries")
}
