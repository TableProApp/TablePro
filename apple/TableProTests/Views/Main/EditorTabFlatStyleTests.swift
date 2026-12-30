//
//  EditorTabFlatStyleTests.swift
//  TableProTests
//

import AppKit
import TableProTestSupport
import Testing

@testable import TablePro

private final class WindowBackground: NSView {
    override func draw(_ dirtyRect: NSRect) {
        NSColor.windowBackgroundColor.setFill()
        dirtyRect.fill()
    }
}

// The bar of macOS 13 to 15, drawn here on whatever system runs the tests.
@MainActor
struct EditorTabFlatStyleTests {
    private static let width: CGFloat = 628

    private func makeStrip(
        items: [EditorTabItem] = EditorTabItem.samples(titles: ["Album", "Artist", "Customer", "Track"], selected: 1),
        appearance: NSAppearance.Name = .aqua
    ) -> (NSView, EditorTabStripView) {
        let frame = NSRect(x: 0, y: 0, width: Self.width, height: EditorTabStripStyle.flat.bandHeight)
        let window = NSWindow(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: appearance)
        let host = WindowBackground(frame: frame)
        window.contentView = host
        let strip = EditorTabStripView(frame: frame, style: .flat)
        host.addSubview(strip)
        strip.commands = .stub()
        strip.apply(items)
        strip.items.forEach { strip.itemView(for: $0.id)?.isWindowActive = true }
        host.layoutSubtreeIfNeeded()
        return (host, strip)
    }

    private func tabs(of strip: EditorTabStripView) throws -> [EditorTabItemView] {
        try strip.items.map { try #require(strip.itemView(for: $0.id)) }
    }

    // Near the bottom of the band, clear of the titles.
    private func brightness(of host: NSView, at columns: [CGFloat]) throws -> [CGFloat] {
        let rep = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        let scale = CGFloat(rep.pixelsHigh) / host.bounds.height
        return try columns.map { column in
            let color = rep.colorAt(x: Int(column * scale), y: Int(24 * scale))
            return try #require(color?.usingColorSpace(.deviceRGB)).brightnessComponent
        }
    }

    @Test("The band is 28 points and the tabs fill it edge to edge, up to the new tab button")
    func tabsFillTheBand() throws {
        let (_, strip) = makeStrip()
        let frames = try tabs(of: strip).map(\.frame)

        #expect(EditorTabStripStyle.flat.bandHeight == 28)
        #expect(strip.track.frame == strip.bounds)
        #expect(strip.scrollView.frame == CGRect(x: 0, y: 0, width: 600, height: 28))
        #expect(strip.newTabButton.frame == CGRect(x: 600, y: 0, width: 28, height: 28))
        #expect(frames.map(\.minX) == [0, 150, 300, 450])
        #expect(frames.allSatisfy { $0.size == CGSize(width: 150, height: 28) })
        #expect(strip.selectionView == nil)
    }

    @Test("The band is the titlebar's material and follows the window's active state")
    func bandIsTitlebarMaterial() throws {
        let (_, strip) = makeStrip()
        let band = try #require(strip.track as? NSVisualEffectView)

        #expect(band.material == .titlebar)
        #expect(band.state == .followsWindowActiveState)
    }

    @Test("A line stands between every two tabs, the selected one's neighbours included")
    func separatorsStandBetweenTabs() throws {
        let (_, strip) = makeStrip()
        let lines = try tabs(of: strip).map { $0.background?.showsLeadingSeparator }

        #expect(lines == [false, true, true, true])
    }

    @Test("The selected tab is lighter than the others in both appearances", arguments: [NSAppearance.Name.aqua, .darkAqua])
    func selectedTabStandsOut(appearance: NSAppearance.Name) throws {
        let (host, _) = makeStrip(appearance: appearance)
        let samples = try brightness(of: host, at: [10, 160, 310, 460])

        #expect(samples[1] - samples[0] > 0.02)
        #expect(abs(samples[0] - samples[2]) < 0.005)
        #expect(abs(samples[0] - samples[3]) < 0.005)
    }

    @Test("The pointer changes an unselected tab's shade and leaves the selected one alone")
    func hoverShadesTheTab() throws {
        let (host, strip) = makeStrip()
        let before = try brightness(of: host, at: [140, 290])
        try tabs(of: strip).forEach { $0.isHovered = true }
        let after = try brightness(of: host, at: [140, 290])

        #expect(after[0] < before[0] - 0.02)
        #expect(abs(after[1] - before[1]) < 0.005)
    }

    @Test("The new tab button is flat and still runs the command")
    func newTabButtonIsFlat() {
        let recorder = EditorTabCommandRecorder()
        let (_, strip) = makeStrip()
        strip.commands = .stub(recorder: recorder)

        #expect(!strip.newTabButton.isBordered)
        strip.newTabButton.performClick(nil)
        #expect(recorder.newTabCount == 1)
    }

    @Test("Pointing at a tab moves no title that has room beside the close button")
    func hoverKeepsAShortTitleStill() throws {
        let (_, strip) = makeStrip()
        let tab = try tabs(of: strip)[0]
        let title = tab.titleField.frame

        tab.isHovered = true
        tab.layoutSubtreeIfNeeded()

        #expect(!tab.closeButton.isHidden)
        #expect(tab.titleField.frame == title)
        #expect(tab.closeButton.frame.maxX < title.minX)
    }

    @Test("Seven tabs with one prefix still tell each other apart at the minimum width")
    func crowdedTitlesStayReadable() throws {
        let titles = ["LG_TD_BOARD", "LG_TD_USERS", "LG_TD_ITEMS", "LG_TD_STORE", "LG_TD_LINES", "LG_TD_CODES", "LG_TD_PRICE"]
        let (_, strip) = makeStrip(items: EditorTabItem.samples(titles: titles))

        for tab in try tabs(of: strip) {
            tab.layoutSubtreeIfNeeded()
            #expect(tab.frame.width == EditorTabStripLayout.minimumTabWidth)
            let needed = ceil(tab.titleField.attributedStringValue.size().width)
            #expect(tab.titleField.frame.width >= needed, "\(tab.item.title) got \(tab.titleField.frame.width) of \(needed)")
        }
    }
}
