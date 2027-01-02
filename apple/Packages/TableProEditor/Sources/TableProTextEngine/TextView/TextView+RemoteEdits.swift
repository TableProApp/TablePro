import AppKit

public extension TextView {
    /// Applies edits someone else made to the same text.
    ///
    /// Nothing here is typing: no filters, no undo, no scrolling to the caret, and no announcement of a selection the
    /// person did not change. Every selection keeps its text, an open composition stays open, and the first line on
    /// screen stays where it is. Whoever merges the edits holds back one that touches the composition.
    /// - Parameter edits: In the coordinates of the text before any of them, not overlapping.
    func applyRemoteEdits(_ edits: [TextReplacement]) {
        let shift = PositionShift(edits)
        guard applyMergedEdits(shift) else { return }
        editorUndoManager?.shiftSharedStep(through: shift)
    }

    /// Whether the edit observers hear about came from ``applyRemoteEdits(_:)`` or from undoing in a shared text.
    var isApplyingRemoteEdits: Bool {
        mergedEditDepth > 0
    }

    /// An undo or a redo in a shared text: the same edit, but the person made it, so the caret goes there.
    internal func applySharedUndo(_ edits: [TextReplacement]) {
        let shift = PositionShift(edits)
        guard applyMergedEdits(shift) else { return }
        let inserted = shift.insertedRanges.filter { !$0.isEmpty }
        if inserted.isEmpty, let first = shift.insertedRanges.first {
            selectionManager.setSelectedRange(first)
        } else {
            selectionManager.setSelectedRanges(inserted)
        }
        scrollSelectionToVisible()
    }

    private func applyMergedEdits(_ shift: PositionShift) -> Bool {
        guard let last = shift.edits.last, last.range.max <= textStorage.length else { return false }
        mergedEditDepth += 1
        defer { mergedEditDepth -= 1 }

        let firstLine = FirstVisibleLine(in: self)
        NotificationCenter.default.post(name: Self.textWillChangeNotification, object: self)
        selectionManager.move(through: shift)
        layoutManager.markedTextManager.move(through: shift)

        // One pass over many edits counts as one wide edit, and that opens every fold between them.
        let isOnePass = shift.edits.count > Self.mostSeparateEdits
        if isOnePass { textStorage.beginEditing() }
        for edit in shift.edits.reversed() {
            delegate?.textView(self, willReplaceContentsIn: edit.range, with: edit.string)
            textStorage.replaceCharacters(
                in: edit.range,
                with: NSAttributedString(string: edit.string, attributes: typingAttributes)
            )
            delegate?.textView(self, didReplaceContentsIn: edit.range, with: edit.string)
        }
        if isOnePass { textStorage.endEditing() }

        emphasisManager?.move(through: shift)
        firstLine?.restore(in: self, through: shift)
        layoutManager.layoutLines()
        selectionManager.didMove()
        if hasMarkedText() { inputContext?.invalidateCharacterCoordinates() }
        NotificationCenter.default.post(name: Self.textDidChangeNotification, object: self)
        return true
    }

    private static let mostSeparateEdits = 64
}

private struct FirstVisibleLine {
    let offset: Int
    let isEmpty: Bool
    let yPos: CGFloat

    @MainActor
    init?(in textView: TextView) {
        guard textView.scrollView != nil,
              let line = textView.layoutManager.textLineForPosition(max(textView.visibleRect.minY, 0)) else { return nil }
        offset = line.range.location
        yPos = line.yPos
        let text = textView.textStorage.mutableString.substring(with: line.range)
        isEmpty = text.trimmingCharacters(in: .newlines).isEmpty
    }

    // Text above a line pushes the line down. An empty line has nothing to hold on to, so text that goes into it shows.
    @MainActor
    func restore(in textView: TextView, through shift: PositionShift) {
        let moved = shift.moved(offset, isEmpty ? .before : .after)
        guard let line = textView.layoutManager.textLineForOffset(moved), line.yPos != yPos else { return }
        textView.updateFrameIfNeeded()
        textView.layoutManagerYAdjustment(line.yPos - yPos)
    }
}
