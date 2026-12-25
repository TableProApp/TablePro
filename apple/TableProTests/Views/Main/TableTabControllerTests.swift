//
//  TableTabControllerTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
import Testing

@testable import TablePro

@MainActor
struct TableTabControllerTests {
    private func token(
        tabId: UUID = UUID(),
        content: QueryResultContent = .grid,
        standsIn: Bool = false
    ) -> TableTabContentToken {
        TableTabContentToken(tabId: tabId, content: content, gridPresentation: nil, standsInForGrid: standsIn)
    }

    private func input(
        token: TableTabContentToken,
        featureTip: Bool = false,
        resultSetBar: Bool = false,
        errorBanner: Bool = false,
        outdatedNotice: Bool = false,
        filterChrome: Bool = false,
        pendingChanges: Bool = false,
        statusBar: Bool = true
    ) -> TableTabInput {
        TableTabInput(
            contentToken: token,
            featureTip: featureTip ? AnyView(Text("tip")) : nil,
            resultSetBar: resultSetBar ? AnyView(Text("rs")) : nil,
            errorBanner: errorBanner ? AnyView(Text("err")) : nil,
            outdatedNotice: outdatedNotice ? AnyView(Text("old")) : nil,
            filterChrome: filterChrome ? AnyView(Text("filter")) : nil,
            content: AnyView(Color.clear),
            pendingChanges: pendingChanges ? AnyView(Text("pending")) : nil,
            statusBar: statusBar ? AnyView(Text("status")) : nil
        )
    }

    // Order of the stack's arranged subviews, fixed by TableTabController.orderedHosts.
    private enum Leaf: Int {
        case featureTip, resultSetBar, errorBanner, outdatedNotice, filterChrome, content, pendingChanges, status
    }

    @Test("Each bar shows or hides by whether the input carries it")
    func barsShowAndHideByInput() throws {
        let controller = TableTabController(input: input(token: token(), errorBanner: true))
        let stack = try #require(controller.view as? NSStackView)
        let views = stack.arrangedSubviews
        #expect(views.count == 8)
        #expect(views[Leaf.featureTip.rawValue].isHidden)
        #expect(views[Leaf.resultSetBar.rawValue].isHidden)
        #expect(!views[Leaf.errorBanner.rawValue].isHidden)
        #expect(views[Leaf.outdatedNotice.rawValue].isHidden)
        #expect(views[Leaf.filterChrome.rawValue].isHidden)
        #expect(!views[Leaf.content.rawValue].isHidden)
        #expect(views[Leaf.pendingChanges.rawValue].isHidden)
        #expect(!views[Leaf.status.rawValue].isHidden)

        controller.apply(input(token: token(), errorBanner: false, filterChrome: true))
        #expect(views[Leaf.errorBanner.rawValue].isHidden)
        #expect(!views[Leaf.filterChrome.rawValue].isHidden)
    }

    @Test("Pending changes show between the grid and the status bar, without touching the grid")
    func pendingChangesBarSitsAboveStatus() throws {
        let id = UUID()
        let controller = TableTabController(input: input(token: token(tabId: id)))
        let stack = try #require(controller.view as? NSStackView)

        controller.apply(input(token: token(tabId: id), pendingChanges: true))
        #expect(!stack.arrangedSubviews[Leaf.pendingChanges.rawValue].isHidden)
        #expect(controller.contentHostUpdateCount == 1)

        controller.apply(input(token: token(tabId: id)))
        #expect(stack.arrangedSubviews[Leaf.pendingChanges.rawValue].isHidden)
    }

    // A bar's height was measured at a width where nothing wraps, so a long failure pushed its own title out of view.
    @Test("The error banner is as tall as its wrapped text at the pane's width, and follows the width both ways")
    func errorBannerFitsItsWrappedText() throws {
        let banner = InlineErrorBanner(
            message: String(repeating: "ERROR 1064 (42000): You have an error in your SQL syntax. ", count: 6),
            steps: QueryFailureSteps(tryAgain: {}, editFilter: {}, showDetails: {}),
            keepsPreviousResult: true,
            onDismiss: {}
        )
        var tabInput = input(token: token())
        tabInput.errorBanner = AnyView(banner)
        let controller = TableTabController(input: tabInput)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 500), styleMask: [.titled], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = controller.view
        let stack = try #require(controller.view as? NSStackView)
        let host = stack.arrangedSubviews[Leaf.errorBanner.rawValue]

        for width in [900, 400, 1_200] as [CGFloat] {
            window.setContentSize(NSSize(width: width, height: 500))
            stack.layoutSubtreeIfNeeded()
            let wanted = NSHostingController(rootView: banner)
                .sizeThatFits(in: NSSize(width: width, height: .greatestFiniteMagnitude)).height
            #expect(stack.frame.width == width)
            #expect(abs(host.frame.height - wanted) <= 1, "\(host.frame.height) for \(wanted) at \(width)pt")
        }
    }

    @Test("A hidden status bar hides its leaf")
    func statusBarHides() throws {
        let controller = TableTabController(input: input(token: token(), statusBar: false))
        let stack = try #require(controller.view as? NSStackView)
        #expect(stack.arrangedSubviews[Leaf.status.rawValue].isHidden)
    }

    @Test("The grid host is held still while the content token is unchanged, and reassigns when it changes")
    func gridHeldWhileTokenUnchanged() {
        let id = UUID()
        let controller = TableTabController(input: input(token: token(tabId: id)))
        #expect(controller.contentHostUpdateCount == 1) // the forced initial apply

        // A status-only and a bar-only pass with the same grid token must not touch the grid.
        controller.apply(input(token: token(tabId: id)))
        controller.apply(input(token: token(tabId: id), errorBanner: true))
        #expect(controller.contentHostUpdateCount == 1)

        // A different tab (new token) reassigns the content.
        controller.apply(input(token: token(tabId: UUID())))
        #expect(controller.contentHostUpdateCount == 2)
    }

    @Test("A non-grid mode reassigns its content on every pass")
    func nonGridReassignsEachApply() {
        let id = UUID()
        let controller = TableTabController(input: input(token: token(tabId: id, content: .json)))
        #expect(controller.contentHostUpdateCount == 1)
        controller.apply(input(token: token(tabId: id, content: .json)))
        #expect(controller.contentHostUpdateCount == 2)
    }
}
