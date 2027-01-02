//
//  FakeLiveEditing.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport

// One query as the core holds it: the text, and what it has for the editor.
final class FakeLiveQuery: LiveQueryHandle, @unchecked Sendable {
    private let lock = NSLock()
    private var shared: String
    private var steps: [LiveStepInfo] = []
    private var mine: String?
    private var flags = (away: false, older: false)
    private var current: LiveStateInfo
    private(set) var told: [(edits: [LiveEditInfo], step: LiveUndoStepTag)] = []
    private(set) var selections: [[LiveSelectionInfo]] = []
    private(set) var words: [LiveRangeInfo?] = []
    private(set) var calls: [String] = []
    private(set) var accepted: [LiveRangeInfo] = []
    private(set) var saved: [String] = []
    private var undoStep: [LiveEditInfo]?
    private var conflicting: String?

    init(_ text: String, people: [LivePersonInfo] = []) {
        shared = text
        current = FakeLiveEditing.state(people: people)
    }

    var text: String { lock.withLock { shared } }

    // Others changed the text. As in the core, it waits for the next `take`.
    func receive(_ edits: [LiveEditInfo], away: Bool = false, older: Bool = false) {
        lock.withLock {
            steps.append(LiveStepInfo(edits: edits))
            flags = (flags.away || away, flags.older || older)
        }
    }

    func put(_ state: LiveStateInfo) {
        lock.withLock { current = state }
    }

    func give(mine text: String) {
        lock.withLock { mine = text }
    }

    func give(undo edits: [LiveEditInfo]) {
        lock.withLock { undoStep = edits }
    }

    func give(conflict text: String) {
        lock.withLock { conflicting = text }
    }

    static func applying(_ edits: [LiveEditInfo], to text: String) -> String {
        let changed = NSMutableString(string: text)
        for edit in edits.sorted(by: { $0.at > $1.at }) {
            changed.replaceCharacters(in: edit.range, with: edit.string)
        }
        return changed as String
    }

    func attach() -> String { text }
    func state() -> LiveStateInfo { lock.withLock { current } }

    func edited(edits: [LiveEditInfo], step: LiveUndoStepTag) -> Bool {
        lock.withLock {
            shared = Self.applying(edits, to: shared)
            told.append((edits, step))
        }
        return false
    }

    func accepted(ranges: [LiveRangeInfo], joined: Bool) { lock.withLock { accepted += ranges } }
    func selected(selections: [LiveSelectionInfo]) { lock.withLock { self.selections.append(selections) } }

    func undo() -> [LiveEditInfo]? {
        lock.withLock {
            defer { undoStep = nil }
            if let undoStep { shared = Self.applying(undoStep, to: shared) }
            return undoStep
        }
    }

    func redo() -> [LiveEditInfo]? { nil }

    func take(word: LiveRangeInfo?) -> LiveTakenInfo {
        lock.withLock {
            words.append(word)
            defer { (steps, mine, flags) = ([], nil, (false, false)) }
            for step in steps { shared = Self.applying(step.edits, to: shared) }
            return LiveTakenInfo(
                steps: steps, mine: mine, changedWhileAway: flags.away, underOlderKey: flags.older, state: current
            )
        }
    }

    func kept() { note("kept") }
    func decided() { note("decided") }
    func resume() { note("resume") }
    func saves(text: String) { lock.withLock { saved.append(text) } }
    func savedChanged() async throws { note("savedChanged") }
    func conflict() -> String? { lock.withLock { conflicting } }

    func settleConflict(shown: String, takeTheSaved: Bool) -> [LiveEditInfo]? {
        lock.withLock {
            guard shown == conflicting, let conflicting else { return nil }
            self.conflicting = nil
            calls.append(takeTheSaved ? "took the saved" : "kept the shared")
            guard takeTheSaved else { return [] }
            let edits = [LiveEditInfo(NSRange(location: 0, length: (shared as NSString).length), conflicting)]
            shared = conflicting
            return edits
        }
    }

    func joinAgain() { note("joinAgain") }
    func leave() async throws { note("leave") }

    private func note(_ call: String) {
        lock.withLock { calls.append(call) }
    }
}

final class FakeLiveEditing: @unchecked Sendable {
    struct Opened {
        let vault: String
        let query: String
        let saved: String
        let text: String
    }

    private let lock = NSLock()
    private var vaults: Set<String> = []
    private var next: Result<FakeLiveQuery, CoreError>?
    private var gate: AsyncGate?
    private var unsent: [UnsentLiveTextInfo] = []
    private(set) var opened: [Opened] = []
    private(set) var startedOver: [String] = []
    private(set) var discarded: [String] = []
    private(set) var listeners: [any LiveQueryListener] = []

    static func state(
        _ phase: LivePhaseInfo = .together,
        people: [LivePersonInfo] = [],
        undecided: Bool = false,
        unconfirmed: Bool = false,
        conflict: Bool = false
    ) -> LiveStateInfo {
        LiveStateInfo(
            phase: phase,
            unsent: false,
            tooLong: false,
            sendingStopped: false,
            undecided: undecided,
            unconfirmed: unconfirmed,
            conflict: conflict,
            notStored: nil,
            canUndo: false,
            canRedo: false,
            people: people
        )
    }

    static func person(_ account: String, session: String = "s1", at head: UInt32? = 0, color: UInt8 = 0) -> LivePersonInfo {
        LivePersonInfo(
            account: account,
            session: session,
            color: color,
            selections: head.map { [LiveSelectionInfo(anchor: $0, head: $0)] } ?? [],
            uncompared: false
        )
    }

    func offer(_ vaults: Set<String>) { lock.withLock { self.vaults = vaults } }
    func answer(_ next: Result<FakeLiveQuery, CoreError>) { lock.withLock { self.next = next } }
    func holdNextOpen(at gate: AsyncGate) { lock.withLock { self.gate = gate } }
    func hold(unsent: [UnsentLiveTextInfo]) { lock.withLock { self.unsent = unsent } }
    func offers(_ vault: String) -> Bool { lock.withLock { vaults.contains(vault) } }
    var unsentTexts: [UnsentLiveTextInfo] { lock.withLock { unsent } }

    func open(_ asked: Opened, _ listener: any LiveQueryListener) async throws -> FakeLiveQuery {
        let (next, gate) = lock.withLock {
            opened.append(asked)
            listeners.append(listener)
            defer { self.gate = nil }
            return (self.next, self.gate)
        }
        await gate?.wait()
        return try next?.get() ?? FakeLiveQuery(asked.text)
    }

    func startOver(_ query: String) { lock.withLock { startedOver.append(query) } }

    func discard(_ vault: String, _ query: String) {
        lock.withLock {
            discarded.append(query)
            unsent.removeAll { $0.vault == vault && $0.queryId == query }
        }
    }
}

extension FakeTeamLibraryEngine {
    func canEditTogether(vault: String) throws -> Bool { live.offers(vault) }

    func openLiveEditing(
        vault: String,
        queryId: String,
        saved: String,
        text: String,
        listener: any LiveQueryListener
    ) async throws -> any LiveQueryHandle {
        try signedIn()
        return try await live.open(.init(vault: vault, query: queryId, saved: saved, text: text), listener)
    }

    func unsentLiveTexts() async throws -> [UnsentLiveTextInfo] { live.unsentTexts }
    func discardLiveText(vault: String, queryId: String) async throws { live.discard(vault, queryId) }
    func startLiveQueryOver(vault: String, queryId: String) async throws { live.startOver(queryId) }
}
