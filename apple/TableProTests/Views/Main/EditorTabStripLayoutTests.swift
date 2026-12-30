import CoreGraphics
import Foundation
@testable import TablePro
import Testing

@MainActor
struct EditorTabStripLayoutTests {
    private static var styles: [EditorTabStripStyle] {
        if #available(macOS 26.0, *) { return [.flat, .glass] }
        return [.flat]
    }

    private static func layout(
        width: CGFloat,
        title: CGFloat,
        leading: Bool = false,
        trailing: Bool = false,
        style: EditorTabStripStyle
    ) -> EditorTabContentLayout {
        EditorTabContentLayout(
            bounds: CGRect(x: 0, y: 0, width: width, height: EditorTabStripLayout.tabHeight),
            titleSize: CGSize(width: title, height: 16),
            showsLeadingSlot: leading,
            showsTrailingSlot: trailing,
            style: style
        )
    }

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
        #expect(Self.styles.allSatisfy { EditorTabStripLayout.tabHeight <= $0.bandHeight })
        #expect(EditorTabStripLayout.newTabButtonSize == EditorTabStripLayout.tabHeight)
    }

    @Test("A tab's symbol and title sit in its middle, whether or not a slot beside them shows something")
    func contentIsCentred() {
        let gap = EditorTabStripLayout.slotSpacing
        for style in Self.styles {
            let plain = Self.layout(width: 200, title: 40, style: style)
            #expect(plain.title.minX == plain.symbol.maxX + gap)
            #expect(abs((plain.symbol.minX + plain.title.maxX) / 2 - 100) <= 0.5)
            #expect(abs(plain.symbol.midY - EditorTabStripLayout.tabHeight / 2) <= 0.5)

            for (leading, trailing) in [(true, false), (false, true), (true, true)] {
                let busy = Self.layout(width: 200, title: 40, leading: leading, trailing: trailing, style: style)
                #expect(busy.symbol == plain.symbol)
                #expect(busy.title == plain.title)
            }
        }
    }

    @Test("In a tab of the minimum width the title takes the room of the slots that show nothing")
    func titleUsesEmptySlots() {
        for style in Self.styles {
            let plain = Self.layout(width: EditorTabStripLayout.minimumTabWidth, title: 600, style: style)
            #expect(plain.title.width == 84)
            #expect(plain.title.maxX <= EditorTabStripLayout.minimumTabWidth - EditorTabStripLayout.contentInset)
        }
    }

    @Test("A long title gives way to a slot that shows something and never runs under it")
    func longTitleKeepsClearOfTheSlots() {
        let width = EditorTabStripLayout.minimumTabWidth
        for style in Self.styles {
            let hovered = Self.layout(width: width, title: 600, leading: true, style: style)
            #expect(hovered.leadingSlot.minX >= style.slotInset)
            #expect(hovered.symbol.minX >= hovered.leadingSlot.maxX + EditorTabStripLayout.slotSpacing)
            #expect(hovered.title.maxX == width - EditorTabStripLayout.contentInset)

            let pinned = Self.layout(width: width, title: 600, trailing: true, style: style)
            #expect(pinned.symbol.minX == EditorTabStripLayout.contentInset)
            #expect(pinned.title.maxX + EditorTabStripLayout.slotSpacing <= pinned.trailingSlot.minX)
            #expect(pinned.trailingSlot.maxX <= width - style.slotInset)

            let both = Self.layout(width: width, title: 600, leading: true, trailing: true, style: style)
            #expect(both.title.width > 0)
        }
    }

    @Test("The flat bar keeps the close button at the tab's edge and the glass bar beside the title")
    func closeSlotFollowsTheStyle() {
        let flat = Self.layout(width: 200, title: 40, leading: true, trailing: true, style: .flat)
        #expect(flat.leadingSlot.minX == 5)
        #expect(flat.trailingSlot.maxX == 195)

        guard #available(macOS 26.0, *) else { return }
        let glass = Self.layout(width: 200, title: 40, leading: true, trailing: true, style: .glass)
        #expect(glass.leadingSlot.maxX + EditorTabStripLayout.slotSpacing == glass.symbol.minX)
        #expect(glass.title.maxX + EditorTabStripLayout.slotSpacing == glass.trailingSlot.minX)
    }
}
