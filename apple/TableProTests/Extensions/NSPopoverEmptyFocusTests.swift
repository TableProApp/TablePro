//
//  NSPopoverEmptyFocusTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct NSPopoverEmptyFocusTests {
    private final class SearchToolbar: NSObject, NSToolbarDelegate {
        private let search = NSToolbarItem.Identifier("search")

        func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [search] }
        func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [search] }

        func toolbar(
            _ toolbar: NSToolbar,
            itemForItemIdentifier identifier: NSToolbarItem.Identifier,
            willBeInsertedIntoToolbar flag: Bool
        ) -> NSToolbarItem? {
            NSSearchToolbarItem(itemIdentifier: identifier)
        }
    }

    @Test("Closing a popover over a window without focus doesn't put the cursor in the toolbar's search field")
    func closingLeavesTheFocusEmpty() async throws {
        let items = SearchToolbar()
        let window = SecondaryWindowShell.makeWindow(
            identifier: "popover-focus-test",
            size: NSSize(width: 700, height: 400),
            minSize: NSSize(width: 300, height: 200)
        )
        window.isReleasedWhenClosed = false
        let toolbar = NSToolbar(identifier: "popover-focus-test")
        toolbar.delegate = items
        window.toolbar = toolbar
        window.orderFront(nil)
        defer { window.close() }
        window.makeFirstResponder(nil)

        let popover = NSPopover()
        popover.animates = false
        let content = NSViewController()
        let field = NSTextField(frame: NSRect(x: 10, y: 10, width: 160, height: 24))
        content.view = NSView(frame: NSRect(x: 0, y: 0, width: 180, height: 60))
        content.view.addSubview(field)
        popover.contentViewController = content
        let observer = popover.leavesFocusEmpty(in: window)
        defer { NotificationCenter.default.removeObserver(observer) }

        let anchor = try #require(window.contentView)
        popover.show(relativeTo: anchor.bounds, of: anchor, preferredEdge: .minY)
        field.window?.makeFirstResponder(field)
        popover.close()

        // The focus is given back on the next turn of the main queue.
        await withCheckedContinuation { done in
            DispatchQueue.main.async { done.resume() }
        }
        #expect(window.firstResponder === window)
    }
}
