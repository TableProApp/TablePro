//
//  QueryMoveFlow.swift
//  TablePro
//

import AppKit
import TableProFFI
import TableProUIModels

// Every way of moving saved queries ends here: the question, the move, its undo, and what is said after.
@MainActor
internal final class QueryMoveFlow {
    struct Presenter {
        var confirm: @MainActor (_ title: String, _ message: String, _ button: String, NSWindow?) async -> Bool
        // True when the person chose the button, false for Close.
        var choose: @MainActor (_ title: String, _ message: String, _ button: String, NSWindow?) async -> Bool
        var fail: @MainActor (_ title: String, _ message: String, NSWindow?) async -> Void
        var note: @MainActor (TeamLibraryPublishing.Message) -> Void

        static let live = Presenter(
            confirm: { title, message, button, window in
                await AlertHelper.confirm(title: title, message: message, confirmButton: button, window: window)
            },
            choose: { title, message, button, window in
                await AlertHelper.ask(
                    AlertContent(title: title, message: message, kind: .choice(
                        [AlertChoice(button)],
                        cancel: String(localized: "Close")
                    )),
                    in: window
                ).answer == 0
            },
            fail: { title, message, window in
                await TeamLibraryPublishing.present(
                    TeamLibraryPublishing.Message(title: title, text: message, isError: true),
                    in: window
                )
            },
            note: { TeamLibraryPublishNotice.shared.message = $0 }
        )
    }

    static let shared = QueryMoveFlow(library: .shared)

    private let library: TeamLibrary
    private let presenter: Presenter
    private let names: QueryMoveText.Names
    private let listedConnectionIDs: @MainActor () -> Set<UUID>
    // Moves the person cancelled that the core still can't take back.
    private var takenBack: Set<QueryMoveEntry.ID> = []

    init(
        library: TeamLibrary,
        presenter: Presenter = .live,
        names: QueryMoveText.Names? = nil,
        listedConnectionIDs: @escaping @MainActor () -> Set<UUID> = {
            Set(ConnectionStorage.shared.loadConnections().map(\.id))
        }
    ) {
        self.library = library
        self.presenter = presenter
        self.listedConnectionIDs = listedConnectionIDs
        self.names = names ?? QueryMoveText.Names { [weak library] in
            library?.teamName(of: $0) ?? String(localized: "Team Library")
        }
    }

    // `shownConnectionID` is the window's: a query of another connection leaves this list when it comes out of a team.
    func move(_ request: QueryMoveRequest, shownConnectionID: UUID?, undoManager: UndoManager?, window: NSWindow?) async {
        guard let teamID = request.teamIDs.first, !request.items.isEmpty else { return }
        let destination = library.destination(teamID)
        let createsKeys = library.writableTeams.contains { $0.id == request.to.teamID && $0.createsKeys }
        let isConfirmed = await presenter.confirm(
            QueryMoveText.question(request, names: names),
            QueryMoveText.consequence(
                request,
                createsKeys: createsKeys,
                leavesVersions: request.from.teamID.map(library.historyVaultIDs.contains) ?? false,
                names: names
            ),
            String(localized: "Move"),
            window
        )
        guard isConfirmed else { return }
        let answered = await run(request, as: destination, window: window)
        guard let moved = answered.moved else { return }
        registerUndo(of: moved, named: QueryMoveText.actionName(to: request.to, names: names), on: undoManager, window: window)
        if answered.isSettled, request.to == .myQueries, Self.leavesList(moved, shownConnectionID: shownConnectionID) {
            presenter.note(QueryMoveText.movedToOtherConnectionNotice)
        }
    }

    private struct Run {
        // What moved or is on its way, or nil when nothing did.
        let moved: QueryMoveRequest?
        let stayed: Set<QueryItemKey>
        // Nothing waits and nothing was kept twice, each of which has a notice of its own.
        let isSettled: Bool
    }

    private func run(
        _ request: QueryMoveRequest,
        as destination: TeamLibraryDestination,
        window: NSWindow?,
        topLevelIfFolderGone: Bool = false
    ) async -> Run {
        // A move of its own: an earlier one of the same item, cancelled or not, says nothing about it.
        takenBack = takenBack.filter { !request.concerns($0) }
        let isOwner = !request.teamIDs.contains { !library.ownedTeamIDs.contains($0) }
        do throws(SavedQueryFailure) {
            let answer = try await send(request, as: destination, topLevelIfFolderGone: topLevelIfFolderGone)
            let refused = answer.refused.map { (key: QueryItemKey($0.item), code: $0.code) }
            if !answer.keptBoth.isEmpty {
                presenter.note(QueryMoveText.keptBothNotice)
            } else if answer.waiting > 0,
                      let notice = QueryMoveText.waitingNotice(
                          for: request.items.map(\.key), problem: answer.problem, isOwner: isOwner
                      ) {
                presenter.note(notice)
            }
            if !refused.isEmpty {
                await presenter.fail(
                    QueryMoveText.refusedTitle(
                        names: refused.map { refusal in request.items.first { $0.key == refusal.key }?.name },
                        of: request.items.count
                    ),
                    Self.lines(refused.map { QueryMoveText.reason(code: $0.code, isOwner: isOwner) }),
                    window
                )
            }
            let stayed = Set(refused.map(\.key))
            return Run(
                moved: request.without(stayed.union(answer.keptBoth.map { QueryItemKey($0) })),
                stayed: stayed,
                isSettled: answer.waiting == 0 && answer.keptBoth.isEmpty
            )
        } catch {
            let nothing = Run(moved: nil, stayed: Set(request.items.map(\.key)), isSettled: false)
            guard let reason = QueryMoveText.reason(error, isOwner: isOwner) else { return nothing }
            let name = request.items.count == 1 ? request.items.first?.name : nil
            await presenter.fail(
                QueryMoveText.refusedTitle(names: name.map { [$0] } ?? request.items.map(\.name), of: request.items.count),
                reason,
                window
            )
            return nothing
        }
    }

    // The core refuses the whole call for a folder that is gone, and names a missing item in its answer instead.
    private func send(
        _ request: QueryMoveRequest,
        as destination: TeamLibraryDestination,
        topLevelIfFolderGone: Bool
    ) async throws(SavedQueryFailure) -> QueryMoveInfo {
        do throws(SavedQueryFailure) {
            return try await library.moveSavedQueries(request, as: destination)
        } catch {
            guard topLevelIfFolderGone, request.toFolder != nil, error == .code("sync.team_library.item_gone") else { throw error }
            var atTopLevel = request
            atTopLevel.toFolder = nil
            return try await library.moveSavedQueries(atTopLevel, as: destination)
        }
    }

    private static func lines(_ reasons: [String]) -> String {
        var seen: Set<String> = []
        return reasons.filter { seen.insert($0).inserted }.joined(separator: "\n\n")
    }

    private static func leavesList(_ request: QueryMoveRequest, shownConnectionID: UUID?) -> Bool {
        let shown = shownConnectionID.map { TeamLibraryID.of($0) }
        return request.items.contains { item in
            item.connectionIDs.contains { $0.lowercased() != shown }
        }
    }

    // MARK: - Undo

    // One entry of the undo stack and its own target there, so an entry for a move that failed can be taken away.
    @MainActor
    private final class Step {
        var request: QueryMoveRequest
        let destination: TeamLibraryDestination

        init(_ request: QueryMoveRequest, destination: TeamLibraryDestination) {
            self.request = request
            self.destination = destination
        }
    }

    // An undo is a move back. Its redo is registered while the undo runs, which is when AppKit files it as one.
    @discardableResult
    private func registerUndo(
        of request: QueryMoveRequest,
        named name: String,
        on undoManager: UndoManager?,
        window: NSWindow?
    ) -> Step? {
        register(request, named: name, on: undoManager) { [weak undoManager, weak window] step in
            self.undo(step, named: name, on: undoManager, window: window)
        }
    }

    private func registerRedo(
        of request: QueryMoveRequest,
        named name: String,
        on undoManager: UndoManager?,
        window: NSWindow?
    ) -> Step? {
        register(request, named: name, on: undoManager) { [weak undoManager, weak window] step in
            self.redo(step, named: name, on: undoManager, window: window)
        }
    }

    private func undo(_ step: Step, named name: String, on undoManager: UndoManager?, window: NSWindow?) {
        let request = step.request
        let redo = registerRedo(of: request, named: name, on: undoManager, window: window)
        Task { [weak undoManager, weak window] in
            var stayed: Set<QueryItemKey> = []
            var back: Set<QueryItemKey> = []
            for part in request.undoing {
                let answered = await run(part, as: step.destination, window: window, topLevelIfFolderGone: true)
                stayed.formUnion(answered.stayed)
                back.formUnion(answered.moved?.items.map(\.key) ?? [])
            }
            keep(redo, of: request.keeping(back), on: undoManager)
            // Undo again takes back what stayed, not the move before it. AppKit drops the redo of the rest for it.
            if let left = request.keeping(stayed) {
                registerUndo(of: left, named: name, on: undoManager, window: window)
            }
        }
    }

    private func redo(_ step: Step, named name: String, on undoManager: UndoManager?, window: NSWindow?) {
        let request = step.request
        let undo = registerUndo(of: request, named: name, on: undoManager, window: window)
        Task { [weak undoManager, weak window] in
            let answered = await run(request, as: step.destination, window: window, topLevelIfFolderGone: true)
            keep(undo, of: answered.moved, on: undoManager)
        }
    }

    // `step` was registered before its move was answered, so it keeps only what moved.
    private func keep(_ step: Step?, of moved: QueryMoveRequest?, on undoManager: UndoManager?) {
        guard let step else { return }
        if let moved {
            step.request = moved
        } else {
            undoManager?.removeAllActions(withTarget: step)
        }
    }

    // An undo manager that doesn't group by event raises on a registration outside a group.
    private func register(
        _ request: QueryMoveRequest,
        named name: String,
        on undoManager: UndoManager?,
        _ action: @escaping @MainActor (Step) -> Void
    ) -> Step? {
        guard let undoManager, let teamID = request.teamIDs.first else { return nil }
        let step = Step(request, destination: library.destination(teamID))
        let opensOwnGroup = !undoManager.groupsByEvent && undoManager.groupingLevel == 0
        if opensOwnGroup { undoManager.beginUndoGrouping() }
        // The undo manager doesn't hold its target, so the handler does.
        undoManager.registerUndo(withTarget: step) { _ in
            MainActor.assumeIsolated { action(step) }
        }
        undoManager.setActionName(name)
        if opensOwnGroup { undoManager.endUndoGrouping() }
        return step
    }

    // MARK: - A move that needs a person

    func cancel(_ entry: QueryMoveEntry, window: NSWindow?) async {
        guard let destination = destination(of: entry) else { return }
        do throws(SavedQueryFailure) {
            if try await library.answerMove(entry, seen: nil, keeping: .source, as: destination) {
                presenter.note(QueryMoveText.keptBothNotice)
            }
            // Still listed, so the core couldn't take it back yet.
            if library.moves.entries.contains(where: { $0.id == entry.id }) {
                takenBack.insert(entry.id)
            } else {
                takenBack.remove(entry.id)
            }
        } catch {
            takenBack.remove(entry.id)
            await fail(entry, error, window: window)
        }
    }

    // A move that asks which copy to keep has its own sheet.
    func showStatus(of entry: QueryMoveEntry, window: NSWindow?) async {
        let title = QueryMoveText.statusTitle(for: entry)
        let reason = QueryMoveText.statusReason(for: entry, isOwner: isOwner(of: entry))
        guard entry.canCancel else {
            await presenter.fail(title, reason, window)
            await dismiss(entry, window: window)
            return
        }
        // Cancelled once already, and still blocked: all that is left is to leave both copies where they are.
        let stops = takenBack.contains(entry.id)
        let chosen = await presenter.choose(
            title,
            stops ? reason + " " + String(localized: "Stopping leaves both copies.") : reason,
            stops ? String(localized: "Stop Trying") : String(localized: "Cancel Move"),
            window
        )
        guard chosen else { return }
        if stops {
            takenBack.remove(entry.id)
            await dismiss(entry, window: window)
        } else {
            await cancel(entry, window: window)
        }
    }

    func copyToMyQueries(_ items: [QueryItemKey], teamID: String, shownConnectionID: UUID?, window: NSWindow?) async {
        let copied = library.content.request(for: items, from: teamID)
        do throws(SavedQueryFailure) {
            let copies = try await library.copyToMyQueries(items, from: library.destination(teamID))
            // The core drops a link to a connection this Mac doesn't list, and the copy then shows in every window.
            let elsewhere = listedConnectionIDs().filter { $0 != shownConnectionID }.map { TeamLibraryID.of($0) }
            if copies > 0, copied.items.contains(where: { !$0.connectionIDs.isDisjoint(with: elsewhere) }) {
                presenter.note(QueryMoveText.copiedToOtherConnectionNotice)
            }
        } catch {
            guard let reason = QueryMoveText.reason(error, isOwner: library.ownedTeamIDs.contains(teamID)) else { return }
            await presenter.fail(String(localized: "Couldn't Copy to My Queries"), reason, window)
        }
    }

    func dismiss(_ entry: QueryMoveEntry, window: NSWindow?) async {
        guard let destination = destination(of: entry) else { return }
        do throws(SavedQueryFailure) {
            try await library.dismissMove(entry, as: destination)
        } catch {
            await fail(entry, error, window: window)
        }
    }

    // False when either copy is another one by now, so the person has to look again.
    @discardableResult
    func answer(
        _ entry: QueryMoveEntry,
        seen: QueryMoveSeenArg?,
        keeping copy: QueryMoveKeepTag,
        window: NSWindow?
    ) async -> Bool {
        guard let destination = destination(of: entry) else { return true }
        do throws(SavedQueryFailure) {
            if try await library.answerMove(entry, seen: seen, keeping: copy, as: destination) {
                presenter.note(QueryMoveText.keptBothNotice)
            }
            return true
        } catch {
            guard error != .code("sync.changed") else { return false }
            await fail(entry, error, window: window)
            return true
        }
    }

    func isOwner(of entry: QueryMoveEntry) -> Bool {
        [entry.from, entry.to].compactMap(\.teamID).allSatisfy { library.ownedTeamIDs.contains($0) }
    }

    private func destination(of entry: QueryMoveEntry) -> TeamLibraryDestination? {
        [entry.from, entry.to].lazy.compactMap(\.teamID).first.map { library.destination($0) }
    }

    private func fail(_ entry: QueryMoveEntry, _ failure: SavedQueryFailure, window: NSWindow?) async {
        guard let reason = QueryMoveText.reason(failure, isOwner: isOwner(of: entry)) else { return }
        await presenter.fail(QueryMoveText.statusTitle(for: entry), reason, window)
    }
}
