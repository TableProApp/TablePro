//
//  FakeQueryMoves.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport

// What the core answers about moves of saved queries, and what it was asked.
final class FakeQueryMoves: @unchecked Sendable {
    struct Move: Equatable {
        let from: QueryPlaceTag
        let to: QueryPlaceTag
        let toFolder: String?
        let items: [TeamLibraryItemRef]
    }

    struct Answer: Equatable {
        let item: TeamLibraryItemRef
        let seen: QueryMoveSeenArg?
        let copy: QueryMoveKeepTag
    }

    // A query the team no longer has, and where else this Mac still finds it.
    struct Departure {
        var isPublished = false
        var isInMyQueries = false
        var isInAnotherTeam = false

        static let moved = Departure(isInMyQueries: true)
        static let deleted = Departure()

        // A publish keeps one id in My Queries and the team, so that copy says nothing of a move while no other team has it.
        var isElsewhere: Bool {
            isInAnotherTeam || (isInMyQueries && !isPublished)
        }
    }

    private let state = NSLock()
    private var held: Result<[QueryMoveStatusInfo], CoreError> = .success([])
    private var moveAnswer: Result<QueryMoveInfo, CoreError>?
    private var answerResult: Result<Bool, CoreError> = .success(false)
    private var saveAnswer: Result<TeamPublishInfo, CoreError> = .success(
        TeamPublishInfo(edits: 1, conflicts: 0, unsent: 0, problem: nil)
    )
    private var departed: [String: Departure] = [:]
    private var goneFolders: Set<String> = []
    private var gate: AsyncGate?
    private var saveGate: AsyncGate?
    private var asked: [Move] = []
    private var given: [Answer] = []
    private var dropped: [TeamLibraryItemRef] = []
    private var edits: [TeamQueryEditArg] = []
    private var calls: [Int] = []
    private var copies: [TeamLibraryItemRef] = []

    var moves: [Move] { state.withLock { asked } }
    var answers: [Answer] { state.withLock { given } }
    var dismissed: [TeamLibraryItemRef] { state.withLock { dropped } }
    // How many queries each save sent. One that is gone refuses the whole call.
    var saveCalls: [Int] { state.withLock { calls } }
    var savedEdits: [TeamQueryEditArg] { state.withLock { edits } }
    var copied: [TeamLibraryItemRef] { state.withLock { copies } }

    func hold(_ statuses: Result<[QueryMoveStatusInfo], CoreError>) {
        state.withLock { held = statuses }
    }

    func answerMoves(with answer: Result<QueryMoveInfo, CoreError>) {
        state.withLock { moveAnswer = answer }
    }

    func answerAnswers(with answer: Result<Bool, CoreError>) {
        state.withLock { answerResult = answer }
    }

    func answerSaves(with answer: Result<TeamPublishInfo, CoreError>) {
        state.withLock { saveAnswer = answer }
    }

    func depart(_ id: String, _ departure: Departure) {
        state.withLock { departed[id] = departure }
    }

    // A move into a folder that is gone is refused whole (`moves.rs`).
    func loseFolder(_ id: String) {
        state.withLock { _ = goneFolders.insert(id) }
    }

    // The next move waits at the gate before it answers.
    func holdNextMove(at gate: AsyncGate) {
        state.withLock { self.gate = gate }
    }

    // The next save waits at the gate before it answers.
    func holdNextSave(at gate: AsyncGate) {
        state.withLock { saveGate = gate }
    }

    fileprivate func statuses() throws -> [QueryMoveStatusInfo] {
        try state.withLock { try held.get() }
    }

    fileprivate func move(_ move: Move) async throws -> QueryMoveInfo {
        let gate = state.withLock { () -> AsyncGate? in
            defer { self.gate = nil }
            asked.append(move)
            return self.gate
        }
        await gate?.wait()
        return try state.withLock {
            if let folder = move.toFolder, goneFolders.contains(folder) {
                throw TeamConflictFixture.failure("sync.team_library.item_gone")
            }
            return try moveAnswer?.get() ?? QueryMoveInfo(
                moved: UInt32(move.items.count), waiting: 0, refused: [], keptBoth: [], problem: nil
            )
        }
    }

    fileprivate func answer(_ answer: Answer) throws -> Bool {
        try state.withLock {
            given.append(answer)
            return try answerResult.get()
        }
    }

    fileprivate func dismiss(_ item: TeamLibraryItemRef) {
        state.withLock { dropped.append(item) }
    }

    fileprivate func save(_ queries: [TeamQueryEditArg]) async throws -> TeamPublishInfo {
        let gate = state.withLock { () -> AsyncGate? in
            defer { saveGate = nil }
            edits += queries
            calls.append(queries.count)
            return saveGate
        }
        await gate?.wait()
        return try state.withLock {
            for query in queries {
                guard let departure = departed[query.edited.id] else { continue }
                // The core's rule for a query gone from the team (ADR 0157, Editing in place): one in another place is
                // refused, and so is a new folder or order alone. Its own tests are `save_gone.rs`.
                guard !departure.isElsewhere, query.changesContent else {
                    throw TeamConflictFixture.failure("sync.team_library.item_gone")
                }
                return TeamPublishInfo(edits: 0, conflicts: 1, unsent: 0, problem: nil)
            }
            return try saveAnswer.get()
        }
    }

    fileprivate func copy(_ items: [TeamLibraryItemRef]) -> [TeamLibraryItemRef] {
        state.withLock {
            copies += items
            return items
        }
    }
}

private extension TeamQueryEditArg {
    var changesContent: Bool {
        guard var before = opened else { return true }
        before.folderId = edited.folderId
        before.sortOrder = edited.sortOrder
        return before != edited
    }
}

extension FakeTeamLibraryEngine {
    func moveSavedQueries(
        expectedOwner: TeamLibraryOwnerArg,
        from: QueryPlaceTag,
        to: QueryPlaceTag,
        toFolder: String?,
        items: [TeamLibraryItemRef]
    ) async throws -> QueryMoveInfo {
        try check(expectedOwner)
        try signedIn()
        return try await moveBook.move(FakeQueryMoves.Move(from: from, to: to, toFolder: toFolder, items: items))
    }

    func queryMoves(expectedOwner: TeamLibraryOwnerArg) async throws -> [QueryMoveStatusInfo] {
        try check(expectedOwner)
        try signedIn()
        return try moveBook.statuses()
    }

    func answerQueryMove(
        expectedOwner: TeamLibraryOwnerArg,
        item: TeamLibraryItemRef,
        from: QueryPlaceTag,
        to: QueryPlaceTag,
        seen: QueryMoveSeenArg?,
        keepCopy: QueryMoveKeepTag
    ) async throws -> Bool {
        try check(expectedOwner)
        try signedIn()
        return try moveBook.answer(FakeQueryMoves.Answer(item: item, seen: seen, copy: keepCopy))
    }

    func dismissQueryMove(
        expectedOwner: TeamLibraryOwnerArg,
        item: TeamLibraryItemRef,
        from: QueryPlaceTag,
        to: QueryPlaceTag
    ) async throws {
        try check(expectedOwner)
        try signedIn()
        moveBook.dismiss(item)
    }

    func saveTeamQueries(
        expectedOwner: TeamLibraryOwnerArg,
        teamId: String,
        folders: [TeamFolderEditArg],
        queries: [TeamQueryEditArg]
    ) async throws -> TeamPublishInfo {
        try check(expectedOwner)
        try signedIn()
        return try await moveBook.save(queries)
    }

    func copyTeamItemsToMyQueries(
        expectedOwner: TeamLibraryOwnerArg,
        teamId: String,
        items: [TeamLibraryItemRef]
    ) async throws -> [TeamLibraryItemRef] {
        try check(expectedOwner)
        try signedIn()
        return moveBook.copy(items)
    }
}
