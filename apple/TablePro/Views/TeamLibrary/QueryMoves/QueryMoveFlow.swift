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
        var fail: @MainActor (_ title: String, _ message: String, NSWindow?) async -> Void
        var note: @MainActor (TeamLibraryPublishing.Message) -> Void

        static let live = Presenter(
            confirm: { title, message, button, window in
                await AlertHelper.confirm(title: title, message: message, confirmButton: button, window: window)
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

    init(library: TeamLibrary, presenter: Presenter = .live, names: QueryMoveText.Names? = nil) {
        self.library = library
        self.presenter = presenter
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
            QueryMoveText.consequence(request, createsKeys: createsKeys, names: names),
            String(localized: "Move"),
            window
        )
        guard isConfirmed, let moved = await run(request, as: destination, window: window) else { return }
        registerUndo(of: moved, named: QueryMoveText.actionName(to: request.to, names: names), on: undoManager, window: window)
        if request.to == .myQueries, Self.leavesList(moved, shownConnectionID: shownConnectionID) {
            presenter.note(QueryMoveText.movedToOtherConnectionNotice)
        }
    }

    // What moved or is on its way, or nil when nothing did.
    private func run(
        _ request: QueryMoveRequest,
        as destination: TeamLibraryDestination,
        window: NSWindow?
    ) async -> QueryMoveRequest? {
        let isOwner = !request.teamIDs.contains { !library.ownedTeamIDs.contains($0) }
        do throws(SavedQueryFailure) {
            let answer = try await library.moveSavedQueries(request, as: destination)
            let refused = answer.refused.map { (key: QueryItemKey($0.item), code: $0.code) }
            if !answer.keptBoth.isEmpty {
                presenter.note(QueryMoveText.keptBothNotice)
            } else if answer.waiting > 0,
                      let notice = QueryMoveText.waitingNotice(problem: answer.problem, isOwner: isOwner) {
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
            return request.without(Set(refused.map(\.key)).union(answer.keptBoth.map(QueryItemKey.init)))
        } catch {
            guard let reason = QueryMoveText.reason(error, isOwner: isOwner) else { return nil }
            let name = request.items.count == 1 ? request.items.first?.name : nil
            await presenter.fail(
                QueryMoveText.refusedTitle(names: name.map { [$0] } ?? request.items.map(\.name), of: request.items.count),
                reason,
                window
            )
            return nil
        }
    }

    private static func lines(_ reasons: [String]) -> String {
        var seen: Set<String> = []
        return reasons.filter { seen.insert($0).inserted }.joined(separator: "\n\n")
    }

    private static func leavesList(_ request: QueryMoveRequest, shownConnectionID: UUID?) -> Bool {
        let shown = shownConnectionID.map(TeamLibraryID.of)
        return request.items.contains { item in
            item.connectionIDs.contains { $0.lowercased() != shown }
        }
    }

    // MARK: - Undo

    // An undo is a move back. Its redo is registered while the undo runs, which is when AppKit files it as one.
    private func registerUndo(
        of request: QueryMoveRequest,
        named name: String,
        on undoManager: UndoManager?,
        window: NSWindow?
    ) {
        guard let undoManager else { return }
        let destination = request.teamIDs.first.map(library.destination)
        undoManager.registerUndo(withTarget: self) { [weak undoManager, weak window] flow in
            MainActor.assumeIsolated {
                guard let destination else { return }
                flow.registerRedo(of: request, named: name, on: undoManager, window: window)
                Task {
                    for back in request.undoing {
                        _ = await flow.run(back, as: destination, window: window)
                    }
                }
            }
        }
        undoManager.setActionName(name)
    }

    private func registerRedo(of request: QueryMoveRequest, named name: String, on undoManager: UndoManager?, window: NSWindow?) {
        guard let undoManager else { return }
        let destination = request.teamIDs.first.map(library.destination)
        undoManager.registerUndo(withTarget: self) { [weak undoManager, weak window] flow in
            MainActor.assumeIsolated {
                guard let destination else { return }
                flow.registerUndo(of: request, named: name, on: undoManager, window: window)
                Task { _ = await flow.run(request, as: destination, window: window) }
            }
        }
        undoManager.setActionName(name)
    }

    // MARK: - A move that needs a person

    func cancel(_ entry: QueryMoveEntry, window: NSWindow?) async {
        await answer(entry, seen: nil, keeping: .source, window: window)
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
        [entry.from, entry.to].lazy.compactMap(\.teamID).first.map(library.destination)
    }

    private func fail(_ entry: QueryMoveEntry, _ failure: SavedQueryFailure, window: NSWindow?) async {
        guard let reason = QueryMoveText.reason(failure, isOwner: isOwner(of: entry)) else { return }
        await presenter.fail(QueryMoveText.statusTitle(for: entry), reason, window)
    }
}
