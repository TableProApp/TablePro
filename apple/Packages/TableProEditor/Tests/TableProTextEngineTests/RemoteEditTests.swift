import AppKit
@testable import TableProTextEngine
import Testing

@MainActor
struct RemoteEditTests {
    private static let notFound = NSRange(location: NSNotFound, length: 0)

    private func edit(_ location: Int, _ length: Int = 0, _ string: String = "") -> TextReplacement {
        TextReplacement(range: NSRange(location: location, length: length), string: string)
    }

    private func makeTextView(_ text: String, selections: [NSRange]) -> TextView {
        let textView = TextView(string: text)
        textView.selectionManager.setSelectedRanges(selections)
        return textView
    }

    private func selections(_ textView: TextView) -> [NSRange] {
        textView.selectionManager.textSelections.map(\.range)
    }

    private func setMarked(_ text: String, in textView: TextView) {
        textView.setMarkedText(
            text,
            selectedRange: NSRange(location: (text as NSString).length, length: 0),
            replacementRange: Self.notFound
        )
    }

    // MARK: - Positions

    @Test
    func aCaretStaysAheadOfTextInsertedAtIt() {
        let shift = PositionShift([edit(3, 0, "abc")])
        #expect(shift.moved(3, .before) == 3)
        #expect(shift.moved(3, .after) == 6)
        #expect(shift.moved(2, .after) == 2)
        #expect(shift.moved(4, .before) == 7)
    }

    @Test
    func aPositionInsideAReplacedRangeGoesBehindTheNewText() {
        let shift = PositionShift([edit(2, 4, "xy")])
        #expect(shift.moved(2, .before) == 2)
        #expect(shift.moved(4, .before) == 4)
        #expect(shift.moved(6, .before) == 4)
        #expect(shift.moved(8, .before) == 6)
    }

    @Test
    func editsAreAllInTheCoordinatesOfTheTextBefore() {
        let shift = PositionShift([edit(10, 2), edit(0, 0, "head ")])
        #expect(shift.moved(5, .before) == 10)
        #expect(shift.moved(12, .before) == 15)
        #expect(shift.insertedRanges == [NSRange(location: 0, length: 5), NSRange(location: 15, length: 0)])
    }

    // MARK: - Selections

    @Test
    func aSelectionKeepsItsTextWhenALineIsAddedAbove() {
        let textView = makeTextView("SELECT 1\nSELECT x", selections: [NSRange(location: 9, length: 6)])
        textView.applyRemoteEdits([edit(0, 0, "-- a\n")])
        #expect(textView.string == "-- a\nSELECT 1\nSELECT x")
        #expect(selections(textView) == [NSRange(location: 14, length: 6)])
    }

    @Test
    func textInsertedAtEitherEndStaysOutsideTheSelection() {
        let textView = makeTextView("abcdef", selections: [NSRange(location: 2, length: 2)])
        textView.applyRemoteEdits([edit(2, 0, "<"), edit(4, 0, ">")])
        #expect(textView.string == "ab<cd>ef")
        #expect(selections(textView) == [NSRange(location: 3, length: 2)])
    }

    @Test
    func everyCaretMoves() {
        let carets = [0, 4, 8].map { NSRange(location: $0, length: 0) }
        let textView = makeTextView("aaa\nbbb\nccc", selections: carets)
        textView.applyRemoteEdits([edit(1, 1), edit(6, 0, "12")])
        #expect(textView.string == "aa\nbb12b\nccc")
        #expect(selections(textView) == [0, 3, 9].map { NSRange(location: $0, length: 0) })
    }

    @Test
    func aSelectionExtendedBackwardsStillGrowsFromItsOtherEnd() throws {
        let textView = makeTextView("one two three", selections: [NSRange(location: 7, length: 0)])
        textView.moveLeftAndModifySelection(nil)
        textView.moveLeftAndModifySelection(nil)
        #expect(selections(textView) == [NSRange(location: 5, length: 2)])
        textView.applyRemoteEdits([edit(0, 0, "0 ")])
        textView.moveLeftAndModifySelection(nil)
        #expect(selections(textView) == [NSRange(location: 6, length: 3)])
    }

    @Test
    func aReadOnlyTextTakesRemoteEdits() {
        let textView = makeTextView("SELECT 1", selections: [NSRange(location: 0, length: 0)])
        textView.isEditable = false
        textView.applyRemoteEdits([edit(7, 1, "2")])
        #expect(textView.string == "SELECT 2")
    }

    @Test
    func anEditPastTheEndChangesNothing() {
        let textView = makeTextView("abc", selections: [NSRange(location: 1, length: 0)])
        textView.applyRemoteEdits([edit(0, 0, "x"), edit(9, 1)])
        #expect(textView.string == "abc")
    }

    // MARK: - Input Methods

    @Test
    func aCompositionStaysOpenWhileTextAboveChanges() {
        let textView = makeTextView("SELECT 1\n", selections: [NSRange(location: 9, length: 0)])
        setMarked("tie", in: textView)
        textView.applyRemoteEdits([edit(0, 0, "-- a\n")])
        #expect(textView.markedRange() == NSRange(location: 14, length: 3))
        setMarked("tiến", in: textView)
        textView.applyRemoteEdits([edit(0, 5)])
        #expect(textView.hasMarkedText())
        textView.insertText("tiếng", replacementRange: Self.notFound)
        #expect(textView.string == "SELECT 1\ntiếng")
        #expect(selections(textView) == [NSRange(location: 14, length: 0)])
    }

    // MARK: - Marks

    @Test
    func anEmphasisFollowsItsTextAndGoesWithIt() throws {
        let textView = makeTextView("one two three", selections: [])
        let manager = try #require(textView.emphasisManager)
        manager.addEmphases([
            Emphasis(range: NSRange(location: 0, length: 3)),
            Emphasis(range: NSRange(location: 8, length: 5), style: .underline(color: .red))
        ], for: "e")
        manager.setWindowedEmphases([
            Emphasis(range: NSRange(location: 0, length: 3), inactive: true),
            Emphasis(range: NSRange(location: 4, length: 3), inactive: true)
        ], for: "w")
        textView.applyRemoteEdits([edit(0, 3), edit(7, 0, "!")])
        #expect(textView.string == " two! three")
        #expect(manager.getEmphases(for: "e").map(\.range) == [NSRange(location: 6, length: 5)])
        #expect(manager.getEmphases(for: "w").map(\.range) == [NSRange(location: 1, length: 3)])
    }

    // MARK: - Scrolling

    private func makeScrolledTextView(lines: Int, scrolledTo line: Int) throws -> (NSScrollView, TextView) {
        let scrollView = NSScrollView(frame: NSRect(x: 0, y: 0, width: 600, height: 300))
        scrollView.scrollerStyle = .overlay
        let textView = TextView(string: "", wrapLines: false)
        scrollView.documentView = textView
        scrollView.tile()
        textView.setText((1...lines).map { "line \($0)" }.joined(separator: "\n"))
        textView.updateFrameIfNeeded()
        let position = try #require(textView.layoutManager.textLineForIndex(line))
        textView.scroll(NSPoint(x: 0, y: position.yPos))
        textView.layoutManager.layoutLines()
        return (scrollView, textView)
    }

    private func firstVisibleText(_ textView: TextView) throws -> String {
        let line = try #require(textView.layoutManager.textLineForPosition(textView.visibleRect.midY))
        return try #require(textView.textStorage.substring(from: line.range))
    }

    @Test
    func linesAddedFarAboveDoNotMoveTheTextOnScreen() throws {
        let (scrollView, textView) = try makeScrolledTextView(lines: 5_000, scrolledTo: 2_500)
        textView.selectionManager.setSelectedRange(NSRange(location: 0, length: 0))
        let shown = try firstVisibleText(textView)
        let before = scrollView.contentView.bounds.minY

        textView.applyRemoteEdits([edit(7, 0, "a\nb\nc\n")])

        #expect(try firstVisibleText(textView) == shown)
        #expect(scrollView.contentView.bounds.minY > before)

        textView.applyRemoteEdits([edit(7, 6)])
        #expect(try firstVisibleText(textView) == shown)
        #expect(abs(scrollView.contentView.bounds.minY - before) <= 0.5)
    }

    @Test
    func anEditBelowTheScreenScrollsNothing() throws {
        let (scrollView, textView) = try makeScrolledTextView(lines: 5_000, scrolledTo: 100)
        let before = scrollView.contentView.bounds.minY
        textView.applyRemoteEdits([edit(textView.textStorage.length, 0, "\nlast")])
        #expect(scrollView.contentView.bounds.minY == before)
    }

    @Test
    func textIntoAnEmptyQueryShowsFromItsFirstLine() throws {
        let (scrollView, textView) = try makeScrolledTextView(lines: 1, scrolledTo: 0)
        textView.setText("")
        let before = scrollView.contentView.bounds.minY
        textView.applyRemoteEdits([edit(0, 0, (1...200).map { "line \($0)" }.joined(separator: "\n"))])
        #expect(scrollView.contentView.bounds.minY == before)
    }
}
