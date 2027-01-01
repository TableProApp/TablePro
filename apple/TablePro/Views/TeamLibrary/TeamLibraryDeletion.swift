//
//  TeamLibraryDeletion.swift
//  TablePro
//

import Foundation
import TableProFFI
import TableProUIModels

// What the welcome window and the Saved Queries sidebar ask before an item leaves the team's library, and say after.
@MainActor
internal enum TeamLibraryDeletion {
    struct Request {
        struct Item: Equatable {
            let teamID: String
            let reference: TeamLibraryItemRef
        }

        let items: [Item]
        let title: String
        let message: String

        static func connections(
            _ connections: [TeamLibraryConnection],
            teamName: (String) -> String?,
            restores: (Item) -> Bool
        ) -> Self {
            let items = connections.map { Item(teamID: $0.teamID, reference: TeamLibraryItemRef(kind: .connection, id: $0.id)) }
            let teamIDs = Set(connections.map(\.teamID))
            let format = connectionsFormat(
                isOne: connections.count == 1,
                inOneVault: teamIDs.count == 1,
                restores: items.allSatisfy(restores)
            )
            let teams = teamIDs.map { name(teamName($0)) }.sorted()
            return Self(
                items: items,
                title: ConnectionDeleteConfirmation(
                    connectionNames: connections.map(\.connection.name),
                    deletesLinkedSavedQueries: false
                ).title,
                message: String(format: format, teams.formatted(.list(type: .and)))
            )
        }

        // The server keeps no version of a password (core ADR 0161).
        private static func connectionsFormat(isOne: Bool, inOneVault: Bool, restores: Bool) -> String {
            switch (restores, isOne, inOneVault) {
            case (false, true, _):
                String(localized: "It’s deleted for everyone in %@, along with the passwords shared for it. This can’t be undone.")
            case (false, false, _):
                String(localized: "They’re deleted for everyone in %@, along with the passwords shared for them. This can’t be undone.")
            case (true, true, _):
                String(localized: """
                    It’s deleted for everyone in %@, along with the passwords shared for it. It can be restored from the vault’s \
                    deleted items, without its passwords.
                    """)
            case (true, false, true):
                String(localized: """
                    They’re deleted for everyone in %@, along with the passwords shared for them. They can be restored from the \
                    vault’s deleted items, without their passwords.
                    """)
            case (true, false, false):
                String(localized: """
                    They’re deleted for everyone in %@, along with the passwords shared for them. They can be restored from each \
                    vault’s deleted items, without their passwords.
                    """)
            }
        }

        // Nil once the query is gone or its team takes no changes, as when its plan ended.
        @MainActor
        static func query(rowID: String, in library: TeamLibrary) -> Self? {
            guard let query = library.content.query(rowID: rowID), library.editableTeamIDs.contains(query.teamID) else { return nil }
            return .query(
                query,
                teamName: { library.teamName(of: $0) },
                restores: { library.restoresDeleted($0.reference, in: $0.teamID) }
            )
        }

        static func query(
            _ query: TeamLibraryQuery,
            teamName: (String) -> String?,
            restores: (Item) -> Bool
        ) -> Self {
            let item = Item(teamID: query.teamID, reference: TeamLibraryItemRef(kind: .query, id: query.id))
            let format = restores(item)
                ? String(localized: "It’s deleted for everyone in %@. It can be restored from the vault’s deleted items.")
                : String(localized: "It’s deleted for everyone in %@. This can’t be undone.")
            return Self(
                items: [item],
                title: String(format: String(localized: "Delete “%@”?"), query.name),
                message: String(format: format, name(teamName(query.teamID)))
            )
        }

        private static func name(_ name: String?) -> String {
            name ?? String(localized: "Unnamed team")
        }
    }

    static func run(
        _ request: Request,
        showConflicts: @escaping @MainActor () -> Void
    ) {
        Task { @MainActor in
            let outcomes = await delete(request.items, through: .shared) {
                await AlertHelper.confirmLoss(
                    title: request.title,
                    message: request.message,
                    confirmButton: String(localized: "Delete")
                )
            }
            guard !outcomes.isEmpty else { return }
            await present(outcomes, showConflicts: showConflicts)
        }
    }

    // One outcome per team. Each destination is taken before the question waits.
    static func delete(
        _ items: [Request.Item],
        through library: TeamLibrary,
        confirm: @MainActor () async -> Bool
    ) async -> [TeamLibraryPublishOutcome] {
        let teams = Dictionary(grouping: items, by: \.teamID)
            .sorted { $0.key < $1.key }
            .map { (destination: library.destination($0.key), references: $0.value.map(\.reference)) }
        guard !teams.isEmpty, await confirm() else { return [] }
        var outcomes: [TeamLibraryPublishOutcome] = []
        for team in teams {
            do throws(TeamLibraryPublishError) {
                outcomes.append(.finished(try await library.removeItems(team.references, from: team.destination)))
            } catch {
                outcomes.append(.ended(by: error))
            }
        }
        return outcomes
    }

    static func message(for outcome: TeamLibraryPublishOutcome) -> TeamLibraryPublishing.Message? {
        switch outcome {
        case .declined, .finished(.published), .finished(.unchanged), .finished(.conflicts),
             .finished(.publishedWithoutPasswords):
            return nil
        case .finished(.queued(let failure)):
            let format = failure.waitsOnTeam
                ? String(localized: "%@ Your changes stay on this Mac until then.")
                : String(localized: "%@ TablePro finishes once the team library answers again.")
            return TeamLibraryPublishing.Message(
                title: String(localized: "Deletion Not Finished Yet"),
                text: String(format: format, TeamLibraryPublishing.failureText(failure)),
                isError: false,
                wait: .edits
            )
        case .failed(let error):
            return TeamLibraryPublishing.Message(
                title: String(localized: "Couldn't Delete from the Team Library"),
                text: text(for: error),
                isError: true
            )
        }
    }

    private static func text(for error: TeamLibraryPublishError) -> String {
        switch error {
        case .notWritable, .failed(.writeForbidden):
            String(localized: "Only the team's owner, admins and editors can delete from its library.")
        case .failed(.refused), .canceled:
            String(localized: "The team library refused the change.")
        case .failed(let failure):
            TeamLibraryPublishing.failureText(failure)
        }
    }

    // Each failure once, and what every team waits for in the one notice the app shows.
    static func messages(for outcomes: [TeamLibraryPublishOutcome]) -> [TeamLibraryPublishing.Message] {
        var messages: [TeamLibraryPublishing.Message] = []
        for message in outcomes.compactMap(message(for:)) where !messages.contains(message) {
            messages.append(message)
        }
        let waiting = messages.filter { !$0.isError }
        guard let first = waiting.first else { return messages }
        let notice = TeamLibraryPublishing.Message(
            title: first.title,
            text: waiting.map(\.text).joined(separator: "\n"),
            isError: false,
            wait: first.wait
        )
        return [notice] + messages.filter(\.isError)
    }

    private static func present(_ outcomes: [TeamLibraryPublishOutcome], showConflicts: () -> Void) async {
        for message in messages(for: outcomes) {
            if message.isError {
                await TeamLibraryPublishing.present(message)
            } else {
                TeamLibraryPublishNotice.shared.message = message
            }
        }
        if outcomes.contains(where: { if case .finished(.conflicts) = $0 { true } else { false } }) {
            showConflicts()
        }
    }
}
