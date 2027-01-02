//
//  LiveEditingEngine.swift
//  TablePro
//

import Foundation
import TableProFFI

// Editing a vault's query together (core ADR 0164). The core has the shared text, the sealed log and its keys; the app
// has the editor.
nonisolated protocol LiveEditingEngine: Sendable {
    func canEditTogether(vault: String) throws -> Bool
    func openLiveEditing(
        vault: String,
        queryId: String,
        saved: String,
        text: String,
        listener: any LiveQueryListener
    ) async throws -> any LiveQueryHandle
    func unsentLiveTexts() async throws -> [UnsentLiveTextInfo]
    func discardLiveText(vault: String, queryId: String) async throws
    func startLiveQueryOver(vault: String, queryId: String) async throws
}

// Every call but the `async` ones answers at once, so they run on the main thread, between two key presses.
nonisolated protocol LiveQueryHandle: AnyObject, Sendable {
    func attach() -> String
    func state() -> LiveStateInfo
    func edited(edits: [LiveEditInfo], step: LiveUndoStepTag) -> Bool
    func accepted(ranges: [LiveRangeInfo], joined: Bool)
    func selected(selections: [LiveSelectionInfo])
    func undo() -> [LiveEditInfo]?
    func redo() -> [LiveEditInfo]?
    func take(word: LiveRangeInfo?) -> LiveTakenInfo
    func kept()
    func decided()
    func resume()
    func saves(text: String)
    func savedChanged() async throws
    func conflict() -> String?
    func settleConflict(shown: String, takeTheSaved: Bool) -> [LiveEditInfo]?
    func joinAgain()
    func leave() async throws
}

extension VaultLiveQuery: LiveQueryHandle {}

extension SyncService: LiveEditingEngine {
    func openLiveEditing(
        vault: String,
        queryId: String,
        saved: String,
        text: String,
        listener: any LiveQueryListener
    ) async throws -> any LiveQueryHandle {
        try await openLiveQuery(vault: vault, queryId: queryId, saved: saved, text: text, listener: listener)
    }
}

// The core calls it from its own threads.
nonisolated final class LiveQuerySignal: LiveQueryListener {
    private let changed: @MainActor @Sendable () -> Void

    init(_ changed: @escaping @MainActor @Sendable () -> Void) {
        self.changed = changed
    }

    func liveQueryChanged() {
        Task { @MainActor [changed] in changed() }
    }
}

extension LiveEditInfo {
    nonisolated init(_ range: NSRange, _ string: String) {
        self.init(at: UInt32(clamping: range.location), delete: UInt32(clamping: range.length), insert: Array(string.utf16))
    }

    nonisolated var range: NSRange { NSRange(location: Int(at), length: Int(delete)) }

    nonisolated var string: String { String(utf16CodeUnits: insert, count: insert.count) }
}
