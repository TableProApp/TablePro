//
//  EditorTabBarControllerTests.swift
//  TableProTests
//

import AppKit
import TableProTestSupport
import Testing

@testable import TablePro

@MainActor
struct EditorTabBarControllerTests {
    private func host(_ bar: EditorTabBarController) -> (SplitItemTopBar, NSViewController) {
        let content = NSViewController()
        content.view = NSView()
        let host = SplitItemTopBar(content: content, bar: bar) { NSSplitViewItem(viewController: $0) }
        return (host, content)
    }

    @Test("The bar keeps one control row's height")
    func barHeight() {
        let bar = EditorTabBarController()
        #expect(bar.view.fittingSize.height == EditorTabStripStyle.current.bandHeight)
    }

    @Test("From macOS 26 the bar is the content item's top accessory and the content keeps its own item")
    func barIsTheSplitItemAccessory() throws {
        guard #available(macOS 26.0, *) else { return }
        let bar = EditorTabBarController()
        let (host, content) = host(bar)
        let accessory = try #require(host.item.topAlignedAccessoryViewControllers.first)

        #expect(host.item.viewController === content)
        #expect(bar.view.isDescendant(of: accessory.view))
    }

    @Test("Hiding collapses the bar without taking its strip down, and is idempotent")
    func hidingKeepsTheStrip() {
        let bar = EditorTabBarController()
        let (host, _) = host(bar)
        let strip = EditorTabStripPaneController()
        bar.show(strip)

        host.setHidden(true, animated: false)
        #expect(host.isHidden)
        #expect(strip.view.isDescendant(of: bar.view))

        host.setHidden(false, animated: false)
        host.setHidden(false, animated: false)
        #expect(!host.isHidden)
    }

    // A collapsed accessory keeps its views, and VoiceOver and XCUITest would still reach the tabs in it.
    @Test("A hidden bar takes its strip out of the accessibility tree, and showing it puts the strip back")
    func hiddenBarLeavesTheAccessibilityTree() {
        let bar = EditorTabBarController()
        let (host, _) = host(bar)
        let strip = EditorTabStripPaneController()
        bar.show(strip)

        host.setHidden(true, animated: false)
        #expect(strip.view.isHiddenOrHasHiddenAncestor)

        host.setHidden(false, animated: false)
        #expect(!strip.view.isHiddenOrHasHiddenAncestor)
    }

    @Test("An animated hide takes the strip out once the bar has closed, and a show puts it back at once")
    func animatedHideLeavesTheAccessibilityTree() async throws {
        let bar = EditorTabBarController()
        let (host, _) = host(bar)
        let strip = EditorTabStripPaneController()
        bar.show(strip)

        host.setHidden(true, animated: true)
        try await waitUntil { strip.view.isHiddenOrHasHiddenAncestor }

        host.setHidden(false, animated: true)
        #expect(!strip.view.isHiddenOrHasHiddenAncestor)
    }

    @Test("The bar shows one connection's strip at a time and swaps rather than stacking")
    func barSwapsHostedStrip() {
        let bar = EditorTabBarController()
        let first = EditorTabStripPaneController()
        let second = EditorTabStripPaneController()

        bar.show(first)
        #expect(bar.shownStrip === first)

        bar.show(second)
        #expect(second.view.superview != nil)
        #expect(first.view.superview == nil)

        // No connection selected shows no strip, rather than keeping the last one and the coordinator it holds.
        bar.show(nil)
        #expect(second.view.superview == nil)
    }

    @Test("A connection window puts no tab strip in its titlebar")
    func windowHasNoTitlebarStrip() throws {
        let fixture = try OffscreenConnectionWindow(size: CGSize(width: 1_000, height: 700))
        defer { fixture.tearDown() }

        #expect(fixture.window.titlebarAccessoryViewControllers.isEmpty)
        #expect(fixture.split.tabBar.view.isDescendant(of: try #require(fixture.window.contentView)))
    }
}
