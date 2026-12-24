import Foundation
@testable import TablePro
import TableProFFI
import Testing

struct TerminalFindBarTests {
    @Test("The count reads from the top as a reader does, though the core counts from the newest match")
    func countReadsFromTheTop() {
        #expect(TerminalFindBar.countText(TerminalSearchState(total: 5, selected: 0)) == String(
            format: String(localized: "%1$lld of %2$lld"), Int64(5), Int64(5)
        ))
        #expect(TerminalFindBar.countText(TerminalSearchState(total: 5, selected: 4)) == String(
            format: String(localized: "%1$lld of %2$lld"), Int64(1), Int64(5)
        ))
    }

    @Test("With no current match the bar shows the total, and none says Not found")
    func countWithoutACurrentMatch() {
        #expect(TerminalFindBar.countText(TerminalSearchState(total: 3, selected: nil)) == String(
            format: String(localized: "%lld matches"), Int64(3)
        ))
        #expect(TerminalFindBar.countText(TerminalSearchState(total: 1, selected: nil)) == String(localized: "1 match"))
        #expect(TerminalFindBar.countText(TerminalSearchState(total: 0, selected: nil)) == String(localized: "Not found"))
    }

    @Test("No match yet in a scrollback still being read says nothing, rather than Not found")
    func pendingSearchSaysNothingYet() {
        #expect(TerminalFindBar.countText(TerminalSearchState(total: 0, selected: nil, pending: true)).isEmpty)
        #expect(TerminalFindBar.countText(TerminalSearchState(total: 2, selected: nil, pending: true)) == String(
            format: String(localized: "%lld matches"), Int64(2)
        ))
    }

    @Test("A current match the trimmed scrollback took leaves the total")
    func staleCurrentMatch() {
        #expect(TerminalFindBar.countText(TerminalSearchState(total: 2, selected: 2)) == String(
            format: String(localized: "%lld matches"), Int64(2)
        ))
    }
}

struct TerminalDragAutoscrollTests {
    private func rows(_ pointerY: CGFloat) -> Int {
        TerminalDragAutoscroll.rows(pointerY: pointerY, top: 400, bottom: 100, cellHeight: 20)
    }

    @Test("Inside the rows the drag scrolls nothing")
    func insideScrollsNothing() {
        #expect(rows(400) == 0)
        #expect(rows(250) == 0)
        #expect(rows(100) == 0)
    }

    @Test("Past the top it scrolls up into history, past the bottom down, a row at the edge and more further out")
    func pastAnEdgeScrolls() {
        #expect(rows(401) == -1)
        #expect(rows(445) == -3)
        #expect(rows(99) == 1)
        #expect(rows(41) == 3)
    }

    @Test("Far past an edge the speed stops at its cap")
    func speedIsCapped() {
        #expect(rows(5000) == -TerminalDragAutoscroll.maxRows)
        #expect(rows(-5000) == TerminalDragAutoscroll.maxRows)
        #expect(TerminalDragAutoscroll.rows(pointerY: 500, top: 400, bottom: 100, cellHeight: 0) == 0)
    }
}
