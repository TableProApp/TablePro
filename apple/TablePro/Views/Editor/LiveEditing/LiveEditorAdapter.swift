//
//  LiveEditorAdapter.swift
//  TablePro
//

import AppKit
import TableProEditorKit
import TableProFFI
import TableProTextEngine

// The one editor of a window, for the tab in front.
@MainActor
internal final class LiveEditorAdapter: LiveEditorSurface {
    private let controller: TextViewController
    private let cursors: LiveCursorOverlay
    private weak var session: LiveQuerySession?

    init(controller: TextViewController, session: LiveQuerySession, nameOf: @escaping @MainActor (String) -> String) {
        self.controller = controller
        self.session = session
        cursors = LiveCursorOverlay(textView: controller.textView, nameOf: nameOf)
    }

    var liveText: String { controller.textView.string }

    var liveSelections: [NSRange] {
        controller.textView.selectionManager.textSelections.map(\.range)
    }

    var liveOpenWord: NSRange? {
        let marked = controller.textView.markedRange()
        return marked.location == NSNotFound ? nil : marked
    }

    func applyLive(_ edits: [TextReplacement]) {
        controller.applyRemoteEdits(edits)
    }

    func setLiveHistory(_ history: (any SharedTextHistory)?) {
        controller.sharedHistory = history
    }

    func showLivePeople(_ people: [LivePersonInfo]) {
        cursors.show(people)
    }

    func textChanged() {
        cursors.draw()
    }

    func selectionChanged() {
        session?.editorChanged()
    }

    func documentReplaced() {
        session?.documentReplaced()
    }

    func remove() {
        cursors.remove()
    }

    func goToLive(_ offset: Int) {
        let range = NSRange(location: offset, length: 0).clampedToTextLength(controller.textView.textStorage.length)
        controller.setCursorPositions([CursorPosition(range: range)], scrollToVisible: true)
        controller.textView.window?.makeFirstResponder(controller.textView)
    }
}
