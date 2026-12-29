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
        let createsKeys = library.writableTeams.first { $0.id == teamID }?.createsKeys ?? false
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
            guard await confirm(count: count, createsKeys: createsKeys) else { return }
            // A move can have run behind the question, and its queries are the team's now.
            await library.movesFinished()
            let favorites = await SQLFavoriteManager.shared.fetchFavorites()
            let folders = await SQLFavoriteManager.shared.fetchFolders()
            let outcome: TeamLibraryPublishOutcome
            do throws(TeamLibraryPublishError) {
                outcome = .finished(try await library.publishSavedQueries(
                    favorites: favorites,
                    folders: folders,
                    to: destination
                ))
            } catch {
                outcome = .ended(by: error)
            }
            await TeamLibraryPublishing.present(outcome, showConflicts: showConflicts)
        }
    }

    private static func confirm(count: Int, createsKeys: Bool) async -> Bool {
        await AlertHelper.confirm(
            title: String(localized: "Publish Saved Queries to Your Team?"),
            message: TeamLibraryPublishing.confirmation(
                String.localizedStringWithFormat(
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
