import AppKit
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

// Vends a bare item: the check reads identifiers only, and the app's own items validate later against an owner and a
// window the test does not keep alive.
@MainActor
private final class BareItemVendor: NSObject, NSToolbarDelegate {
    func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        NSToolbarItem(itemIdentifier: itemIdentifier)
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [MainWindowToolbar.activity]
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        []
    }
}

@MainActor
struct ToolbarActivityPresenceTests {
    @Test("The activity area counts as shown only while the toolbar is visible and holds it")
    func showsActivityAreaFollowsTheToolbar() async throws {
        // Autosave off and a private identifier: the test host shares the app's defaults.
        let toolbar = NSToolbar(identifier: "com.TablePro.tests.presence.\(UUID().uuidString)")
        toolbar.autosavesConfiguration = false
        let vendor = BareItemVendor()
        toolbar.delegate = vendor
        // A toolbar reads as hidden until a window holds it; this window is never ordered in.
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 800, height: 400),
            styleMask: [.titled],
            backing: .buffered,
            defer: true
        )
        window.isReleasedWhenClosed = false
        window.toolbar = toolbar
        toolbar.isVisible = true
        toolbar.insertItem(withItemIdentifier: MainWindowToolbar.activity, at: 0)
        try await waitUntil { toolbar.items.count == 1 }
        #expect(toolbar.isVisible)
        #expect(MainSplitViewController.showsActivityArea(in: toolbar))

        toolbar.isVisible = false
        #expect(!MainSplitViewController.showsActivityArea(in: toolbar))

        toolbar.isVisible = true
        toolbar.removeItem(at: 0)
        try await waitUntil { toolbar.items.isEmpty }
        #expect(!MainSplitViewController.showsActivityArea(in: toolbar))
        #expect(!MainSplitViewController.showsActivityArea(in: nil))
        window.toolbar = nil
        withExtendedLifetime(vendor) {}
    }
}
