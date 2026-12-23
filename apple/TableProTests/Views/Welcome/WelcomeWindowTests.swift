import AppKit
@testable import TablePro
import SwiftUI
import Testing

@MainActor
struct WelcomeWindowTests {
    private let fixture: WelcomeLibraryFixture
    private let window: NSWindow
    private let split: WelcomeSplitViewController
    private let toolbar: WelcomeToolbarController

    init() throws {
        fixture = try WelcomeLibraryFixture()
        window = WelcomeWindowController.makeWelcomeWindow()
        toolbar = WelcomeToolbarController(viewModel: fixture.viewModel)
        toolbar.install(in: window)
        split = WelcomeSplitViewController(viewModel: fixture.viewModel)
        window.contentViewController = split
        window.contentMinSize = WelcomeWindowController.minimumContentSize
    }

    private var sidebar: NSSplitViewItem {
        split.splitViewItems[0]
    }

    private func layOut(width: CGFloat, height: CGFloat = 500) {
        window.setContentSize(NSSize(width: width, height: height))
        window.contentView?.layoutSubtreeIfNeeded()
    }

    @Test("Welcome goes full screen and into a full-screen tile")
    func fullScreenCapable() {
        let behavior = window.collectionBehavior
        #expect(behavior.contains(.fullScreenPrimary))
        #expect(!behavior.contains(.fullScreenNone))
        #expect(!behavior.contains(.fullScreenDisallowsTiling))
    }

    @Test("The window shrinks to 640 by 400, under half of a 1440 point screen")
    func minimumFitsAHalfTile() {
        #expect(WelcomeWindowController.minimumContentSize == NSSize(width: 640, height: 400))
        #expect(WelcomeWindowController.minimumContentSize.width * 2 <= 1_440)
    }

    @Test("Below the reveal width the sidebar hides, and it comes back when the window widens")
    func sidebarFollowsTheWidth() {
        layOut(width: 900)
        #expect(!sidebar.isCollapsed)

        layOut(width: 700)
        #expect(sidebar.isCollapsed)

        layOut(width: split.sidebarRevealWidth)
        #expect(!sidebar.isCollapsed)
    }

    @Test("The empty list takes over the panel's commands only while the panel is hidden")
    func listKnowsWhenThePanelIsHidden() {
        layOut(width: 900)
        #expect(!fixture.viewModel.isActionsPanelHidden)

        layOut(width: 700)
        #expect(fixture.viewModel.isActionsPanelHidden)

        layOut(width: 900)
        #expect(!fixture.viewModel.isActionsPanelHidden)
    }

    @Test("Hiding and showing the sidebar keeps the window's width")
    func collapseKeepsTheWindowWidth() {
        layOut(width: 700)
        #expect(sidebar.isCollapsed)
        #expect(abs(window.contentLayoutRect.width - 700) < 1)

        layOut(width: 900)
        #expect(!sidebar.isCollapsed)
        #expect(abs(window.contentLayoutRect.width - 900) < 1)
    }

    @Test("The split view never holds the window wider than its minimum")
    func splitAllowsTheMinimumWidth() {
        let minimum = WelcomeWindowController.minimumContentSize.width
        layOut(width: 900)
        #expect(window.minFullScreenContentSize.width <= minimum)

        layOut(width: minimum)
        #expect(sidebar.isCollapsed)
        #expect(abs(window.contentLayoutRect.width - minimum) < 1)
    }

    // A stack taller than its proposal reports its own height, so a larger answer means the checkbox runs off the bottom.
    @Test("At the minimum height the sidebar's buttons and launch checkbox fit under the toolbar")
    func sidebarFitsTheMinimumHeight() {
        layOut(width: 900, height: WelcomeWindowController.minimumContentSize.height)
        #expect(!sidebar.isCollapsed)
        let available = window.contentLayoutRect.height
        let pane = NSHostingController(rootView: WelcomeSidebarPane(viewModel: fixture.viewModel))
        let size = pane.sizeThatFits(in: NSSize(width: WelcomeSplitViewController.sidebarWidth, height: available))
        #expect(size.height <= available + 1)
    }
}
