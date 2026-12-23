import Foundation
import TableProModels

// The row open beside the grid. The grid's screen keeps it, so a resize that moves the row between its column and
// a screen of its own keeps the row and what was typed in it.
@MainActor
@Observable
final class RowInspectorModel {
    // Kept after a close until the row has left the screen, so it never slides away empty.
    private(set) var detail: RowDetailViewModel?
    private(set) var isOpen = false
    var isAskingToDiscard = false
    // A resize closes a sheet the row presents, with the JSON typed in it. So beside the grid the grid's screen
    // presents the JSON editor, and a pushed row stays pushed until its own is closed.
    var jsonEditorOverGrid: IndexedRow<String>?
    var jsonEditorOverRow: IndexedRow<String>?

    // One hold for both places, so a resize never lets go of the scene in between.
    let hold = SceneEditorHold()

    private var page = LoadedPage(clears: 0, firstAbsoluteIndex: 0)
    @ObservationIgnored private var requested: RequestedRow?

    // Where the open row's own copy of the page came from.
    private struct LoadedPage {
        let clears: Int
        let firstAbsoluteIndex: Int
    }

    private struct RequestedRow {
        let clears: Int
        let absoluteIndex: Int
    }

    var staysPushed: Bool { jsonEditorOverRow != nil }

    var isEditing: Bool { isOpen && detail?.isEditing == true }
    var hasUnsavedEdits: Bool { isOpen && detail?.hasUnsavedEdits == true }

    // The open row's place in the grid. Nil once the page was replaced or trimmed past the row.
    func openIndex(in window: RowWindow) -> Int? {
        guard isOpen, let detail, page.clears == window.clears else { return nil }
        let index = page.firstAbsoluteIndex + detail.currentIndex - window.firstAbsoluteIndex
        return window.rows.indices.contains(index) ? index : nil
    }

    // A row with unsaved edits stays until the person agrees to discard them.
    func open(_ index: Int, of window: RowWindow, makeDetail: (Int) -> RowDetailViewModel) {
        guard window.rows.indices.contains(index), openIndex(in: window) != index else { return }
        if hasUnsavedEdits {
            guard detail?.isSaving != true else { return }
            requested = RequestedRow(clears: window.clears, absoluteIndex: window.firstAbsoluteIndex + index)
            isAskingToDiscard = true
            return
        }
        show(index, of: window, makeDetail: makeDetail)
    }

    func discardAndOpenRequested(in window: RowWindow, makeDetail: (Int) -> RowDetailViewModel) {
        guard let requested else { return }
        self.requested = nil
        detail?.cancelEditing()
        // The page may have been replaced while the question was up, and another row sits there now.
        guard requested.clears == window.clears else { return }
        let index = requested.absoluteIndex - window.firstAbsoluteIndex
        guard window.rows.indices.contains(index) else { return }
        show(index, of: window, makeDetail: makeDetail)
    }

    // The grid replaced its page. The open row follows to its new place, and closes when it isn't there. An edit in
    // progress keeps the row it started on.
    func follow(
        _ window: RowWindow,
        indexOfRow: (RowDetailViewModel) -> Int?,
        makeDetail: (Int) -> RowDetailViewModel
    ) {
        guard isOpen, let detail, !detail.isEditing, page.clears != window.clears else { return }
        guard let index = indexOfRow(detail) else {
            close()
            return
        }
        show(index, of: window, makeDetail: makeDetail)
    }

    func close() {
        guard !hasUnsavedEdits else { return }
        if isEditing { detail?.cancelEditing() }
        isOpen = false
    }

    func forgetClosedRow() {
        guard !isOpen else { return }
        detail = nil
    }

    private func show(_ index: Int, of window: RowWindow, makeDetail: (Int) -> RowDetailViewModel) {
        let position = window.firstAbsoluteIndex + index - page.firstAbsoluteIndex
        // Another row of the same page: the loaded values and the place in the list of fields stay.
        if isOpen, let detail, page.clears == window.clears, detail.rows.indices.contains(position) {
            if detail.isEditing { detail.cancelEditing() }
            detail.currentIndex = position
            return
        }
        detail = makeDetail(index)
        page = LoadedPage(clears: window.clears, firstAbsoluteIndex: window.firstAbsoluteIndex)
        isOpen = true
    }
}
