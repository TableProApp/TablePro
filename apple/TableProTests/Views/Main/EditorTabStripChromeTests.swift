//
//  EditorTabStripChromeTests.swift
//  TableProTests
//

import AppKit
import TableProTestSupport
import Testing

@testable import TablePro

// The strip paints only its track, so the host stands in for the column's window background around it.
private final class Backdrop: NSView {
    override func draw(_ dirtyRect: NSRect) {
        NSColor.windowBackgroundColor.setFill()
        dirtyRect.fill()
    }
}

// Key and main come apart when a panel or sheet takes key, which a test window cannot do by itself.
private final class StateWindow: NSWindow {
    var reportsKey = true
    var reportsMain = true
    override var isKeyWindow: Bool { reportsKey }
    override var isMainWindow: Bool { reportsMain }
}

@MainActor
struct EditorTabStripChromeTests {
    private static let width: CGFloat = 600
    private static let margin: CGFloat = 20
    private static let style = EditorTabStripStyle.current
    private static var bandHeight: CGFloat { style.bandHeight }
    private static var totalHeight: CGFloat { bandHeight + margin * 2 }

    private static var tabRow: CGFloat { margin + bandHeight / 2 }
    private static var contentRows: [CGFloat] { Array(stride(from: tabRow - 4, through: tabRow + 4, by: 1)) }
    private static var backdropRows: [CGFloat] { [margin / 2, totalHeight - margin / 2] }
    // Inside the track's rim above the run, where nothing but the track's fill is drawn.
    private static var rimRow: CGFloat { margin + style.trackInset / 2 }

    private static var tabWidth: CGFloat {
        (width - EditorTabStripLayout.newTabButtonSize - style.newTabButtonSpacing - style.trackInset * 2) / 3
    }

    private static func tabOrigin(_ index: Int) -> CGFloat {
        style.trackInset + tabWidth * CGFloat(index)
    }

    private static var middleColumn: [CGFloat] { [tabOrigin(1) + tabWidth / 2] }

    private static func titleColumns(ofTabAt index: Int) -> [CGFloat] {
        let centre = tabOrigin(index) + tabWidth / 2
        return Array(stride(from: centre - 30, through: centre + 30, by: 2))
    }

    private func makeHost(
        appearance: NSAppearance.Name,
        isActive: Bool = false,
        items: [EditorTabItem] = EditorTabItem.samples(titles: ["Album", "Artist", "Customer"])
    ) -> (NSView, EditorTabStripView) {
        let frame = NSRect(x: 0, y: 0, width: Self.width, height: Self.totalHeight)
        let host = Backdrop(frame: frame)
        let strip = EditorTabStripView(frame: NSRect(
            x: 0,
            y: Self.margin,
            width: Self.width,
            height: Self.bandHeight
        ))
        host.addSubview(strip)

        let window = NSWindow(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: appearance)
        window.contentView = host

        strip.commands = .stub()
        strip.apply(items)
        strip.items.forEach { strip.itemView(for: $0.id)?.isWindowActive = isActive }
        window.layoutIfNeeded()
        host.layoutSubtreeIfNeeded()
        return (host, strip)
    }

    private func brightness(of view: NSView, rows: [CGFloat], columns: [CGFloat]) -> [CGFloat] {
        guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return [] }
        view.cacheDisplay(in: view.bounds, to: rep)
        let scale = CGFloat(rep.pixelsHigh) / view.bounds.height
        return rows.flatMap { row in
            columns.compactMap { column -> CGFloat? in
                let x = min(rep.pixelsWide - 1, Int(column * scale))
                let y = min(rep.pixelsHigh - 1, Int(row * scale))
                return rep.colorAt(x: x, y: y)?.brightnessComponent
            }
        }
    }

    private func inkContrast(of view: NSView, columns: [CGFloat]) -> CGFloat {
        let samples = brightness(of: view, rows: Self.contentRows, columns: columns)
        guard let low = samples.min(), let high = samples.max() else { return 0 }
        return high - low
    }

    @Test("The selected tab shows its close button only under the pointer, as the system bar does")
    func closeButtonFollowsThePointer() throws {
        let (_, strip) = makeHost(appearance: .aqua, isActive: true)
        let selected = try #require(strip.itemView(for: strip.items[0].id))

        #expect(selected.closeButton.isHidden)

        selected.isHovered = true
        #expect(!selected.closeButton.isHidden)

        selected.isHovered = false
        #expect(selected.closeButton.isHidden)
    }

    @Test("A background window shows no close button under the pointer")
    func backgroundWindowHidesTheCloseButton() throws {
        let (_, strip) = makeHost(appearance: .aqua, isActive: false)
        let selected = try #require(strip.itemView(for: strip.items[0].id))

        selected.isHovered = true

        #expect(selected.closeButton.isHidden)
    }

    @Test("The close button sits on the leading side, next to the symbol and title")
    func closeButtonLeadsTheTitle() throws {
        guard #available(macOS 26.0, *) else { return }
        let (_, strip) = makeHost(appearance: .aqua, isActive: true)
        let tab = try #require(strip.itemView(for: strip.items[1].id))
        tab.isHovered = true
        tab.layoutSubtreeIfNeeded()

        let gap = EditorTabStripLayout.slotSpacing
        #expect(tab.closeButton.frame.maxX + gap <= tab.titleField.frame.minX)
        #expect(tab.titleField.frame.minX - tab.closeButton.frame.maxX
            == EditorTabStripLayout.slotSize + gap * 2 - EditorTabStripLayout.closeButtonOutset)
        #expect(tab.closeButton.frame.minX > EditorTabStripLayout.contentInset)
        #expect(tab.closeButton.frame.width >= IconControlMetrics.minimumSide)
        #expect(tab.closeButton.frame.height >= IconControlMetrics.minimumSide)
    }

    @Test("A tab with unsaved changes shows a dot where the close button goes, and the button under the pointer")
    func pendingDotGivesWayToTheCloseButton() throws {
        var items = EditorTabItem.samples(titles: ["Album", "Artist"])
        items[1] = EditorTabItem.sample(id: items[1].id, title: "Artist", hasPendingChanges: true, position: 2, count: 2)
        let (_, strip) = makeHost(appearance: .aqua, isActive: true, items: items)
        let tab = try #require(strip.itemView(for: items[1].id))
        let clean = try #require(strip.itemView(for: items[0].id))

        #expect(!tab.pendingDot.isHidden)
        #expect(tab.closeButton.isHidden)
        #expect(clean.pendingDot.isHidden)
        let outset = EditorTabStripLayout.closeButtonOutset
        #expect(tab.pendingDot.frame == tab.closeButton.frame.insetBy(dx: outset, dy: outset))

        tab.isHovered = true
        #expect(tab.pendingDot.isHidden)
        #expect(!tab.closeButton.isHidden)

        tab.isHovered = false
        #expect(!tab.pendingDot.isHidden)
    }

    @Test("VoiceOver hears that a tab has unsaved changes")
    func pendingChangesAreSpoken() throws {
        let items = [EditorTabItem.sample(title: "Artist", hasPendingChanges: true)]
        let (_, strip) = makeHost(appearance: .aqua, items: items)
        let tab = try #require(strip.itemView(for: items[0].id))

        let value = try #require(tab.accessibilityValueDescription())
        #expect(value.contains(String(localized: "unsaved changes")))
        #expect(EditorTabItem.sample(title: "Artist").accessibilityDescription
            .contains(String(localized: "unsaved changes")) == false)
    }

    @Test("The selected tab's title reads stronger than its neighbours", arguments: [NSAppearance.Name.aqua, .darkAqua])
    func selectedTitleOutreadsTheOthers(appearance: NSAppearance.Name) {
        let (host, _) = makeHost(appearance: appearance)

        let selected = inkContrast(of: host, columns: Self.titleColumns(ofTabAt: 0))
        let unselected = inkContrast(of: host, columns: Self.titleColumns(ofTabAt: 2))

        #expect(selected > 0.1)
        #expect(unselected > 0.1)
        #expect(selected > unselected)
    }

    @Test("The selection is one system surface under the selected tab, and it follows the selection")
    func selectionFollowsTheSelectedTab() throws {
        guard #available(macOS 26.0, *) else { return }
        let (_, strip) = makeHost(appearance: .aqua, isActive: true)
        let first = try #require(strip.itemView(for: strip.items[0].id))
        let selection = try #require(strip.selectionView)
        #expect(selection is NSGlassEffectView)
        #expect(!selection.isHidden)
        #expect(selection.alphaValue == 1)
        #expect(selection.window === strip.window)
        #expect(selection.frame == first.frame)

        let titles = ["Album", "Artist", "Customer"]
        strip.apply(strip.items.enumerated().map { index, item in
            EditorTabItem.sample(id: item.id, title: titles[index], isSelected: index == 2, position: index + 1, count: 3)
        })
        strip.layoutSubtreeIfNeeded()

        let third = try #require(strip.itemView(for: strip.items[2].id))
        #expect(selection.frame == third.frame)
    }

    @Test("An unselected tab paints nothing over the track", arguments: [NSAppearance.Name.aqua, .darkAqua])
    func unselectedTabShowsTheTrack(appearance: NSAppearance.Name) throws {
        guard #available(macOS 26.0, *) else { return }
        let (host, _) = makeHost(appearance: appearance)
        let edgeColumns = [Self.tabOrigin(2) + 3, Self.tabOrigin(2) + Self.tabWidth - 3]

        let rim = brightness(of: host, rows: [Self.rimRow], columns: Self.middleColumn)
        let edges = brightness(of: host, rows: Self.contentRows, columns: edgeColumns)

        let reference = try #require(rim.first)
        #expect(!edges.isEmpty)
        #expect(edges.allSatisfy { abs($0 - reference) < 0.005 })
    }

    @Test("The track stands off the window background", arguments: [NSAppearance.Name.aqua, .darkAqua])
    func trackReadsAgainstTheBackground(appearance: NSAppearance.Name) throws {
        guard #available(macOS 26.0, *) else { return }
        let (host, _) = makeHost(appearance: appearance)

        let backdrop = try #require(brightness(of: host, rows: Self.backdropRows, columns: Self.middleColumn).first)
        let rim = try #require(brightness(of: host, rows: [Self.rimRow], columns: Self.middleColumn).first)

        #expect(abs(rim - backdrop) > 0.04)
        if appearance == .aqua {
            #expect(rim < backdrop)
        } else {
            #expect(rim > backdrop)
        }
    }

    @Test("The track's fill follows the window into the other appearance")
    func trackFollowsTheWindowAppearance() throws {
        guard #available(macOS 26.0, *) else { return }
        let (host, strip) = makeHost(appearance: .aqua)
        let window = try #require(host.window)

        window.appearance = NSAppearance(named: .darkAqua)
        host.layoutSubtreeIfNeeded()
        // Caching the display runs the layer update, as the window's next display pass would.
        let backdrop = try #require(brightness(of: host, rows: Self.backdropRows, columns: Self.middleColumn).first)
        let rim = try #require(brightness(of: host, rows: [Self.rimRow], columns: Self.middleColumn).first)
        #expect(rim > backdrop)

        let drawn = try #require(strip.track.layer?.backgroundColor.flatMap { NSColor(cgColor: $0)?.usingColorSpace(.sRGB) })
        var expected: NSColor?
        try #require(NSAppearance(named: .darkAqua)).performAsCurrentDrawingAppearance {
            expected = NSColor(cgColor: EditorTabTrack.fill.cgColor)?.usingColorSpace(.sRGB)
        }
        let dark = try #require(expected)
        #expect(abs(drawn.redComponent - dark.redComponent) < 0.01)
        #expect(abs(drawn.alphaComponent - dark.alphaComponent) < 0.01)
    }

    @Test("The track holds the run two points inside it and leaves the new tab button outside")
    func trackHoldsTheRun() throws {
        guard #available(macOS 26.0, *) else { return }
        let (_, strip) = makeHost(appearance: .aqua, isActive: true)
        let track = strip.track.frame
        let inset = Self.style.trackInset

        #expect(inset == 2)
        #expect(track.height == Self.bandHeight)
        #expect(strip.scrollView.frame == track.insetBy(dx: inset, dy: inset))
        #expect(strip.selectionView?.frame.height == EditorTabStripLayout.tabHeight)
        #expect(track.maxX + Self.style.newTabButtonSpacing == strip.newTabButton.frame.minX)
        let trackIndex = try #require(strip.subviews.firstIndex(of: strip.track))
        let runIndex = try #require(strip.subviews.firstIndex(of: strip.scrollView))
        #expect(trackIndex < runIndex)
    }

    @Test("The track is a capsule with no stroke and no shadow")
    func trackIsAPlainCapsule() throws {
        guard #available(macOS 26.0, *) else { return }
        let (_, strip) = makeHost(appearance: .aqua)
        let layer = try #require(strip.track.layer)

        #expect(layer.cornerRadius == strip.track.bounds.height / 2)
        #expect(layer.cornerCurve == .continuous)
        #expect(layer.borderWidth == 0)
        #expect(layer.shadowOpacity == 0)
        #expect(strip.track.isAccessibilityElement() == false)
    }

    private func makeStateHost(canRename: Bool = false) -> (StateWindow, EditorTabStripView) {
        let window = StateWindow(
            contentRect: NSRect(x: 0, y: 0, width: Self.width, height: Self.bandHeight),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        let strip = EditorTabStripView(frame: NSRect(x: 0, y: 0, width: Self.width, height: Self.bandHeight))
        window.contentView = strip
        let items = EditorTabItem.samples(titles: ["Album", "Artist"])
        strip.commands = .stub(
            canRename: canRename,
            renameSeed: { _ in EditorTabRenameSeed(text: "Album", placeholder: "Query 1") }
        )
        strip.apply(items)
        strip.layoutSubtreeIfNeeded()
        return (window, strip)
    }

    @Test("A panel taking key ends a rename but leaves the titles alone while the window stays main")
    func keyLossKeepsTheTitles() async throws {
        let (window, strip) = makeStateHost(canRename: true)
        defer { window.orderOut(nil) }
        let selected = try #require(strip.itemView(for: strip.items[0].id))
        let other = try #require(strip.itemView(for: strip.items[1].id))
        #expect(other.isWindowActive)

        strip.beginRename(strip.items[0].id)
        #expect(strip.isRenaming)

        window.reportsKey = false
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: window)
        try await waitUntil { !strip.isRenaming }

        #expect(window.isMainWindow)
        #expect(other.isWindowActive)
        #expect(selected.titleField.textColor == .labelColor)
        #expect(other.titleField.textColor == .secondaryLabelColor)
    }

    @Test("Titles dim once the window stops being main, and come back when it is main again")
    func titlesFollowTheMainWindow() async throws {
        let (window, strip) = makeStateHost()
        defer { window.orderOut(nil) }
        let selected = try #require(strip.itemView(for: strip.items[0].id))
        let other = try #require(strip.itemView(for: strip.items[1].id))

        window.reportsKey = false
        window.reportsMain = false
        NotificationCenter.default.post(name: NSWindow.didResignMainNotification, object: window)
        try await waitUntil { !other.isWindowActive }

        #expect(selected.titleField.textColor == .secondaryLabelColor)
        #expect(other.titleField.textColor == .tertiaryLabelColor)
        other.isHovered = true
        #expect(other.closeButton.isHidden)

        window.reportsMain = true
        NotificationCenter.default.post(name: NSWindow.didBecomeMainNotification, object: window)
        try await waitUntil { other.isWindowActive }

        #expect(selected.titleField.textColor == .labelColor)
        #expect(other.titleField.textColor == .secondaryLabelColor)
    }
}
