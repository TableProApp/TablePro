//
//  CollapsibleSplitControllerTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct CollapsibleSplitControllerTests {
    @Test("A bottom pane that starts closed opens with more than half the height, and can still be made shorter")
    func firstOpeningIsTall() async throws {
        let controller = CollapsibleSplitController(
            top: Self.pane(), bottom: Self.pane(), autosaveName: "CollapsibleSplitControllerTests", isBottomCollapsed: true
        )
        let window = Self.show(controller)
        defer { window.close() }
        var height: CGFloat { controller.bottomItem.viewController.view.frame.height }

        controller.setBottomCollapsed(false)
        try await waitUntil {
            controller.bottomItem.minimumThickness == CollapsibleSplitController.defaultBottomMinimumThickness && height > 350
        }
        #expect(height < 500)

        controller.splitView.setPosition(450, ofDividerAt: 0)
        controller.view.layoutSubtreeIfNeeded()
        #expect(height < 300)
        #expect(height >= CollapsibleSplitController.defaultBottomMinimumThickness)
    }

    @Test("A bottom pane that starts open has more than half the height, and keeps it through a close and an open")
    func startsOpenTall() async throws {
        let controller = CollapsibleSplitController(
            top: Self.pane(), bottom: Self.pane(), autosaveName: "CollapsibleSplitControllerTests", isBottomCollapsed: false
        )
        let window = Self.show(controller)
        defer { window.close() }
        var height: CGFloat { controller.bottomItem.viewController.view.frame.height }
        let opened = height
        #expect(opened > 350)
        #expect(opened < 500)

        controller.setBottomCollapsed(true)
        try await waitUntil { controller.topItem.viewController.view.frame.height >= controller.splitView.bounds.height - 1 }
        controller.setBottomCollapsed(false)
        try await waitUntil { abs(height - opened) <= 1 }
    }

    @Test("Opened again, the bottom pane takes back the height it was dragged to")
    func laterOpeningsKeepTheHeight() async throws {
        let controller = CollapsibleSplitController(
            top: Self.pane(), bottom: Self.pane(), autosaveName: "CollapsibleSplitControllerTests", isBottomCollapsed: false
        )
        let window = Self.show(controller)
        defer { window.close() }
        controller.splitView.setPosition(440, ofDividerAt: 0)
        controller.view.layoutSubtreeIfNeeded()
        let dragged = controller.bottomItem.viewController.view.frame.height

        controller.setBottomCollapsed(true)
        try await waitUntil { controller.topItem.viewController.view.frame.height >= controller.splitView.bounds.height - 1 }
        controller.setBottomCollapsed(false)
        try await waitUntil { abs(controller.bottomItem.viewController.view.frame.height - dragged) <= 1 }
        #expect(controller.bottomItem.minimumThickness == CollapsibleSplitController.defaultBottomMinimumThickness)
    }

    private static func show(_ controller: CollapsibleSplitController) -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 600, height: 700), styleMask: [.titled], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentViewController = controller
        window.setContentSize(NSSize(width: 600, height: 700))
        controller.view.layoutSubtreeIfNeeded()
        return window
    }

    private static func pane() -> NSViewController {
        let controller = NSViewController()
        controller.view = NSView()
        return controller
    }
}
