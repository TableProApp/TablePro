//
//  TableTabController.swift
//  TablePro
//

import AppKit
import SwiftUI

// Identity of the table tab's content area. While it is unchanged the controller leaves the content
// hosting view alone, so a status-bar or selection pass never re-lays-out the grid. Non-grid modes are
// cheap and reassign every pass; only the grid is held still, since its NSHostingView layout is the cost.
struct TableTabContentToken: Equatable {
    var tabId: UUID
    var content: QueryResultContent
    var gridPresentation: DataTabGridPresentation?
    var standsInForGrid: Bool
}

// The bars above the grid, the grid or its stand-in, and the status bar, each hosted on its own. A caller
// builds every leaf as a view and the controller shows or hides it, so a change in one bar lays out only
// that bar instead of the whole tab.
struct TableTabInput {
    var contentToken: TableTabContentToken
    var featureTip: AnyView?
    var resultSetBar: AnyView?
    var errorBanner: AnyView?
    var outdatedNotice: AnyView?
    var filterChrome: AnyView?
    var content: AnyView
    var pendingChanges: AnyView?
    var statusBar: AnyView?
}

// The data tab in AppKit: the bars, the grid and the status bar as sibling hosting views in a vertical
// stack, SwiftUI only in the leaves. It replaces hosting the whole tab as one `AnyView` whose root was
// reassigned on every editor-area pass, which re-diffed the bars and re-laid-out the grid each time (#4528).
// One controller per window, updated in place; the grid controller it shows is reused across tabs (#4873).
@MainActor
final class TableTabController: NSViewController {
    private let stack = NSStackView()
    private let featureTipHost = TableTabController.makeBarHost()
    private let resultSetBarHost = TableTabController.makeBarHost()
    private let errorBannerHost = TableTabController.makeBarHost()
    private let outdatedNoticeHost = TableTabController.makeBarHost()
    private let filterChromeHost = TableTabController.makeBarHost()
    private let contentHost = NSHostingView(rootView: AnyView(Color.clear))
    private let pendingChangesHost = TableTabController.makeBarHost()
    private let statusHost = TableTabController.makeBarHost()
    private var lastContentToken: TableTabContentToken?
    // Counts reassignments of the content hosting view: a bar or status pass must not touch the grid, so a
    // test proves the grid is held still while the content token is unchanged.
    private(set) var contentHostUpdateCount = 0

    private var orderedHosts: [NSView] {
        [
            featureTipHost, resultSetBarHost, errorBannerHost, outdatedNoticeHost, filterChromeHost, contentHost,
            pendingChangesHost, statusHost
        ]
    }

    init(input: TableTabInput) {
        super.init(nibName: nil, bundle: nil)
        // The grid fills what it is offered; measuring it would pin the window's dividers (split-views.md).
        contentHost.sizingOptions = []
        contentHost.setContentHuggingPriority(.defaultLow, for: .vertical)
        contentHost.setContentCompressionResistancePriority(.defaultLow, for: .vertical)
        apply(input, force: true)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private static func makeBarHost() -> NSHostingView<AnyView> {
        let host = NSHostingView(rootView: AnyView(EmptyView()))
        host.sizingOptions = [.intrinsicContentSize]
        host.setContentHuggingPriority(.required, for: .vertical)
        host.setContentCompressionResistancePriority(.required, for: .vertical)
        return host
    }

    override func loadView() {
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 0
        stack.distribution = .fill
        stack.edgeInsets = NSEdgeInsets()
        stack.translatesAutoresizingMaskIntoConstraints = false
        for host in orderedHosts {
            stack.addArrangedSubview(host)
            // NSStackView's leading alignment does not stretch a view to the stack's width; pin it so each
            // bar and the grid fill the tab horizontally.
            host.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        }
        view = stack
    }

    func apply(_ input: TableTabInput, force: Bool = false) {
        setLeaf(featureTipHost, input.featureTip)
        setLeaf(resultSetBarHost, input.resultSetBar)
        setLeaf(errorBannerHost, input.errorBanner)
        setLeaf(outdatedNoticeHost, input.outdatedNotice)
        setLeaf(filterChromeHost, input.filterChrome)

        // Hold the grid still while nothing about the content changed; reassign for any non-grid mode,
        // whose view is cheap and whose live updates it reads through its own model reader.
        let heldGrid = !force && lastContentToken == input.contentToken && input.contentToken.content == .grid
        if !heldGrid {
            contentHost.rootView = input.content
            contentHostUpdateCount += 1
        }
        lastContentToken = input.contentToken

        setLeaf(pendingChangesHost, input.pendingChanges)
        setLeaf(statusHost, input.statusBar)
    }

    func teardown() {
        for host in orderedHosts.compactMap({ $0 as? NSHostingView<AnyView> }) {
            host.rootView = AnyView(EmptyView())
        }
    }

    private func setLeaf(_ host: NSHostingView<AnyView>, _ view: AnyView?) {
        if let view {
            host.rootView = view
            host.isHidden = false
        } else {
            host.isHidden = true
            host.rootView = AnyView(EmptyView())
        }
    }
}
