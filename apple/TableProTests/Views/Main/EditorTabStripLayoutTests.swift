import CoreGraphics
import Foundation
@testable import TablePro
import Testing

struct EditorTabStripLayoutTests {
    @Test("Tabs share the viewport equally once each share clears the minimum")
    func equalShare() {
        let width = EditorTabStripLayout.tabWidth(forViewport: 600, count: 4)
        #expect(width == 150)
    }

    @Test("A crowded viewport stops shrinking at 120 points, so the strip scrolls instead")
    func minimumWidthFloor() {
        let width = EditorTabStripLayout.tabWidth(forViewport: 400, count: 20)
        #expect(width == EditorTabStripLayout.minimumTabWidth)
        #expect(EditorTabStripLayout.minimumTabWidth == 120)
    }

    @Test("An empty tab list does not divide by zero")
    func emptyList() {
        let width = EditorTabStripLayout.tabWidth(forViewport: 400, count: 0)
        #expect(width == EditorTabStripLayout.minimumTabWidth)
    }

    @Test("A tab is one regular control row inside the band")
    func tabFitsTheBand() {
        #expect(EditorTabStripLayout.tabHeight <= EditorTabStripLayout.bandHeight)
        #expect(EditorTabStripLayout.newTabButtonSize == EditorTabStripLayout.tabHeight)
    }

    @Test("A tab's symbol and title sit in its middle, with the close slot before them and the status slot after")
    func contentIsCentred() {
        let bounds = CGRect(x: 0, y: 0, width: 200, height: EditorTabStripLayout.tabHeight)
        let layout = EditorTabContentLayout(bounds: bounds, titleSize: CGSize(width: 40, height: 16))
        let gap = EditorTabStripLayout.slotSpacing

        #expect(layout.symbol.minX == layout.leadingSlot.maxX + gap)
        #expect(layout.title.minX == layout.symbol.maxX + gap)
        #expect(layout.trailingSlot.minX == layout.title.maxX + gap)
        #expect(abs((layout.leadingSlot.minX - bounds.minX) - (bounds.maxX - layout.trailingSlot.maxX)) <= 1)
        #expect(abs(layout.symbol.midY - bounds.midY) <= 0.5)
    }

    @Test("A long title truncates inside the tab's insets rather than pushing the slots out")
    func longTitleStaysInside() {
        let bounds = CGRect(x: 0, y: 0, width: EditorTabStripLayout.minimumTabWidth, height: EditorTabStripLayout.tabHeight)
        let layout = EditorTabContentLayout(bounds: bounds, titleSize: CGSize(width: 600, height: 16))

        #expect(layout.leadingSlot.minX >= EditorTabStripLayout.contentInset - 1)
        #expect(layout.trailingSlot.maxX <= bounds.maxX - EditorTabStripLayout.contentInset + 1)
        #expect(layout.title.width > 0)
    }
}
