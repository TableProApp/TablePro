import AppKit
import TableProTextEngine

public extension TextViewController {
    // What someone else typed in the same text. It is not typing here: no filters, no completion, no undo step, and
    // the popup stays open unless the word it completes changed.
    func applyRemoteEdits(_ edits: [TextReplacement]) {
        guard let textView else { return }
        let shift = PositionShift(edits)
        guard !shift.isEmpty else { return }
        SuggestionController.shared.textWillShift(shift, in: self)

        let wasUnfiltered = isApplyingUnfilteredEdits
        isApplyingUnfilteredEdits = true
        textView.applyRemoteEdits(edits)
        isApplyingUnfilteredEdits = wasUnfiltered

        SuggestionController.shared.textDidShift(in: self)
        for coordinator in textCoordinators.values() {
            coordinator.textViewDidApplyRemoteEdits(controller: self, shift: shift)
        }
    }

    // While it is set, Undo and Redo ask it, and every local edit is told to it.
    var sharedHistory: (any SharedTextHistory)? {
        get { textView?.editorUndoManager?.sharedHistory }
        set { textView?.editorUndoManager?.sharedHistory = newValue }
    }
}
