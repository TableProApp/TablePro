import AppKit
@testable import TableProTextEngine
import Testing

@MainActor
private final class SharedHistorySpy: SharedTextHistory {
    struct Recorded: Equatable {
        let edit: TextReplacement
        let step: SharedEditStep
    }

    var canUndo = true
    var canRedo = false
    var recorded: [Recorded] = []
    var compositions: [[NSRange]] = []
    var undoAnswer: [TextReplacement]?

    func record(_ edit: TextReplacement, step: SharedEditStep) {
        recorded.append(Recorded(edit: edit, step: step))
    }

    func recordComposition(in ranges: [NSRange], step: SharedEditStep) {
        compositions.append(ranges)
    }

    func undo() -> [TextReplacement]? { undoAnswer }
    func redo() -> [TextReplacement]? { nil }
}

@MainActor
struct SharedHistoryTests {
    private static let notFound = NSRange(location: NSNotFound, length: 0)
    private let history = SharedHistorySpy()

    private func edit(_ location: Int, _ length: Int = 0, _ string: String = "") -> TextReplacement {
        TextReplacement(range: NSRange(location: location, length: length), string: string)
    }

    private func makeTextView(_ text: String, caret: Int) -> TextView {
        let textView = TextView(string: text)
        textView.selectionManager.setSelectedRange(NSRange(location: caret, length: 0))
        textView.editorUndoManager?.sharedHistory = history
        return textView
    }

    private func type(_ text: String, in textView: TextView) {
        for character in text { textView.insertText(String(character), replacementRange: Self.notFound) }
    }

    @Test
    func typingIsToldEditByEditAndARunIsOneStep() {
        let textView = makeTextView("ab", caret: 1)
        type("xy\n", in: textView)
        #expect(history.recorded.map(\.edit) == [edit(1, 0, "x"), edit(2, 0, "y"), edit(3, 0, "\n")])
        #expect(history.recorded.map(\.step) == [.new, .joined, .new])
    }

    @Test
    func aTextThatHadWindowsLineEndsGetsLineFeedsOnly() {
        let textView = TextView(string: "a\r\nb\r\n")
        #expect(textView.layoutManager.detectedLineEnding == .carriageReturnLineFeed)
        textView.editorUndoManager?.sharedHistory = history
        textView.selectionManager.setSelectedRange(NSRange(location: 6, length: 0))
        textView.insertNewline(nil)
        textView.replaceCharacters(in: NSRange(location: 0, length: 0), with: "x\r\ny\rz")
        #expect(history.recorded.map(\.edit) == [edit(6, 0, "\n"), edit(0, 0, "x\ny\nz")])

        // The text stays as the others left it.
        textView.editorUndoManager?.sharedHistory = nil
        #expect(textView.layoutManager.detectedLineEnding == .lineFeed)
    }

    @Test
    func aRemoteEditAboveDoesNotBreakTheRun() {
        let textView = makeTextView("ab", caret: 1)
        type("x", in: textView)
        textView.applyRemoteEdits([edit(0, 0, "-- a\n")])
        type("y", in: textView)
        #expect(textView.string == "-- a\naxyb")
        #expect(history.recorded.map(\.step) == [.new, .joined])
        #expect(history.recorded.last?.edit == edit(7, 0, "y"))
    }

    @Test
    func aRemoteEditIsNotTold() {
        let textView = makeTextView("ab", caret: 1)
        textView.applyRemoteEdits([edit(0, 0, "x")])
        #expect(history.recorded.isEmpty)
    }

    @Test
    func aGroupIsOneStep() {
        let textView = makeTextView("a a", caret: 0)
        textView.undoManager?.beginUndoGrouping()
        textView.replaceCharacters([edit(0, 1, "b"), edit(2, 1, "b")])
        textView.undoManager?.endUndoGrouping()
        type("z", in: textView)
        #expect(history.recorded.map(\.step) == [.new, .joined, .new])
    }

    @Test
    func aCompositionIsTextAtOnceAndAStepWhenItEnds() {
        let textView = makeTextView("ab", caret: 1)
        for stage in ["t", "tê"] {
            textView.setMarkedText(stage, selectedRange: Self.notFound, replacementRange: Self.notFound)
        }
        #expect(history.recorded.map(\.step) == [.unrecorded, .unrecorded])
        textView.unmarkText()
        #expect(history.compositions == [[NSRange(location: 1, length: 2)]])
    }

    @Test
    func undoAppliesWhatTheSharedHistoryAnswers() {
        let textView = makeTextView("one two", caret: 0)
        history.undoAnswer = [edit(0, 3), edit(7, 0, "!")]
        textView.undoManager?.undo()
        #expect(textView.string == " two!")
        #expect(textView.selectionManager.textSelections.map(\.range) == [NSRange(location: 4, length: 1)])
        #expect(history.recorded.isEmpty)
        #expect(textView.undoManager?.canUndo == true)
        #expect(textView.undoManager?.canRedo == false)
    }

    @Test
    func theEditorsOwnHistoryIsEmptyBeforeAndAfter() {
        let textView = TextView(string: "")
        type("a", in: textView)
        textView.editorUndoManager?.sharedHistory = history
        type("b", in: textView)
        textView.editorUndoManager?.sharedHistory = nil
        #expect(textView.undoManager?.canUndo == false)
    }
}
