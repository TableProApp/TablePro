//
//  EditorUndoHistories.swift
//  TablePro
//

import AppKit
import TableProEditorKit
import TableProTextEngine

// What a query tab leaves in the shared editor while another tab is shown. Every part is a place in `text`, so it
// comes back only while the tab still holds that text.
struct EditorTabHistory {
    let text: String
    let undo: EditorUndoHistory?
    let vimMarks: VimDocumentMarks?
    let selection: [NSRange]
    let scrollPosition: CGPoint
}

@MainActor
final class EditorUndoHistories {
    private var entries: [UUID: EditorTabHistory] = [:]

    /// The documents of the tabs the editor does not show, keyed by tab id, so switching back rebuilds nothing.
    let documents = EditorDocumentCache()

    func store(_ history: EditorTabHistory?, for tabId: UUID) {
        entries[tabId] = history
    }

    func take(for tabId: UUID) -> EditorTabHistory? {
        entries.removeValue(forKey: tabId)
    }

    /// The tab's text changed through these while another tab was shown, and its places moved with it.
    func move(_ tabId: UUID, to text: String, through shifts: [PositionShift]) {
        guard let saved = entries[tabId] else { return }
        entries[tabId] = EditorTabHistory(
            text: text,
            undo: nil,
            vimMarks: nil,
            selection: saved.selection.map { range in shifts.reduce(range) { $1.moved($0) } },
            scrollPosition: saved.scrollPosition
        )
    }

    func forget(_ tabId: UUID) {
        entries.removeValue(forKey: tabId)
        documents.forget(AnyHashable(tabId))
    }

    func forgetAll(except openTabIds: Set<UUID>) {
        documents.forgetAll(except: Set(openTabIds.map { AnyHashable($0) }))
        guard entries.keys.contains(where: { !openTabIds.contains($0) }) else { return }
        entries = entries.filter { openTabIds.contains($0.key) }
    }
}
