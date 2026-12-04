//
//  CellEditorArrowExitTests.swift
//  TableProTests
//

import Foundation
import Testing

@testable import TablePro

// Up and Down carry the editor to the adjacent row only from the line at that end (#2569, #4443).
struct CellEditorArrowExitTests {
    private func exit(_ value: String, selection: NSRange) -> CellEditorArrowExit {
        CellEditorArrowExit(text: value as NSString, selection: selection)
    }

    @Test("A single line leaves the cell in both directions")
    func singleLineLeavesInBothDirections() {
        let placement = exit("alpha", selection: NSRange(location: 2, length: 0))

        #expect(placement.canExitUp)
        #expect(placement.canExitDown)
    }

    // A short value opens fully selected, which is where the first arrow press lands.
    @Test("A fully selected single line still leaves the cell")
    func fullySelectedSingleLineStillLeaves() {
        let placement = exit("alpha", selection: NSRange(location: 0, length: 5))

        #expect(placement.canExitUp)
        #expect(placement.canExitDown)
    }

    @Test("An empty value leaves the cell in both directions")
    func emptyValueLeaves() {
        let placement = exit("", selection: NSRange(location: 0, length: 0))

        #expect(placement.canExitUp)
        #expect(placement.canExitDown)
    }

    @Test("The middle line of a multi-line value keeps both arrows")
    func middleLineKeepsBothArrows() {
        let placement = exit("a\nb\nc", selection: NSRange(location: 2, length: 0))

        #expect(!placement.canExitUp)
        #expect(!placement.canExitDown)
    }

    @Test("The first line of a multi-line value leaves upwards only")
    func firstLineLeavesUpwardsOnly() {
        let placement = exit("a\nb\nc", selection: NSRange(location: 0, length: 0))

        #expect(placement.canExitUp)
        #expect(!placement.canExitDown)
    }

    @Test("The last line of a multi-line value leaves downwards only")
    func lastLineLeavesDownwardsOnly() {
        let placement = exit("a\nb\nc", selection: NSRange(location: 5, length: 0))

        #expect(!placement.canExitUp)
        #expect(placement.canExitDown)
    }

    // A caret just before the closing break is still on the line above the empty one.
    @Test("A trailing break still counts as a line below")
    func trailingBreakCountsAsLineBelow() {
        let placement = exit("a\n", selection: NSRange(location: 1, length: 0))

        #expect(placement.canExitUp)
        #expect(!placement.canExitDown)
    }

    // The arrow collapses a selection first, and the press after that is the one that leaves.
    @Test("A selection inside a multi-line value keeps both arrows")
    func selectionInsideMultiLineKeepsBothArrows() {
        let placement = exit("a\nb\nc", selection: NSRange(location: 0, length: 5))

        #expect(!placement.canExitUp)
        #expect(!placement.canExitDown)
    }

    @Test("A carriage return starts a line the same way a newline does")
    func carriageReturnStartsALine() {
        let placement = exit("a\r\nb", selection: NSRange(location: 4, length: 0))

        #expect(!placement.canExitUp)
        #expect(placement.canExitDown)
    }

    // A stale selection from the text view must not read past the end.
    @Test("A selection past the end of the value is clamped")
    func selectionPastTheEndIsClamped() {
        let placement = exit("alpha", selection: NSRange(location: 40, length: 10))

        #expect(placement.canExitUp)
        #expect(placement.canExitDown)
    }

    // A wrapped paragraph of four visual lines, each 10 units long.
    private func wrapped(_ location: Int, _ isUpstream: Bool) -> CellEditorArrowExit.LinePlacement {
        let line = location / 10
        let boundary = location % 10 == 0 && location > 0
        let shown = boundary && isUpstream ? line - 1 : line
        return CellEditorArrowExit.LinePlacement(isFirst: shown <= 0, isLast: shown >= 3)
    }

    @Test("Inside a wrapped paragraph Up stays until the first visual line and Down until the last")
    func wrappedParagraphFollowsVisualLines() {
        let value = String(repeating: "x", count: 40) as NSString
        let second = CellEditorArrowExit(text: value, selection: NSRange(location: 15, length: 0), placement: wrapped)
        let first = CellEditorArrowExit(text: value, selection: NSRange(location: 5, length: 0), placement: wrapped)
        let last = CellEditorArrowExit(text: value, selection: NSRange(location: 35, length: 0), placement: wrapped)

        #expect(!second.canExitUp)
        #expect(!second.canExitDown)
        #expect(first.canExitUp)
        #expect(!first.canExitDown)
        #expect(last.canExitDown)
        #expect(!last.canExitUp)
    }

    @Test("At a soft break the affinity decides the line")
    func softBreakAffinity() {
        let value = String(repeating: "x", count: 40) as NSString
        let upstream = CellEditorArrowExit(text: value, selection: NSRange(location: 10, length: 0), isUpstream: true, placement: wrapped)
        let downstream = CellEditorArrowExit(text: value, selection: NSRange(location: 10, length: 0), isUpstream: false, placement: wrapped)

        #expect(upstream.canExitUp)
        #expect(!downstream.canExitUp)
    }

    @Test("A fully selected wrapped paragraph leaves on the first press, a selection inside it collapses first")
    func selectionOverWrappedParagraph() {
        let value = String(repeating: "x", count: 40) as NSString
        let all = CellEditorArrowExit(text: value, selection: NSRange(location: 0, length: 40), placement: wrapped)
        let inside = CellEditorArrowExit(text: value, selection: NSRange(location: 15, length: 10), placement: wrapped)

        #expect(all.canExitUp)
        #expect(all.canExitDown)
        #expect(!inside.canExitUp)
        #expect(!inside.canExitDown)
    }

    @Test("Line breaks above and below settle a caret without asking for the visual line")
    func breaksSettleWithoutLayout() {
        var asked = 0
        let exit = CellEditorArrowExit(text: "a\nb\nc", selection: NSRange(location: 2, length: 0)) { _, _ in
            asked += 1
            return .only
        }

        #expect(!exit.canExitUp)
        #expect(!exit.canExitDown)
        #expect(asked == 0)
    }
}
