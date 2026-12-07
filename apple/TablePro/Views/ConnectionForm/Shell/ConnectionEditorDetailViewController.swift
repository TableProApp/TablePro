//
//  ConnectionEditorDetailViewController.swift
//  TablePro
//

import AppKit
import SwiftUI

// One hosting controller per visited pane, kept while the editor is open: rebuilding a pane on every tab change drops
// its scroll position and @State. Only the shown one is in the window: a hidden hosting view still re-renders on every
// store change, which made a keystroke cost one render per visited pane.
@MainActor
final class ConnectionEditorDetailViewController: NSViewController {
    enum Content: Equatable {
        case pane(ConnectionEditorPane)
        case recordMissing
    }

    private let store: ConnectionEditorStore
    private let onCloseMissingRecord: () -> Void
    private let makePage: @MainActor (ConnectionEditorPane) -> AnyView
    private var paneHosts: [ConnectionEditorPane: NSHostingController<AnyView>] = [:]
    private var recordMissingHost: NSHostingController<ConnectionEditorRecordMissingView>?
    private(set) var shownContent: Content?

    init(
        store: ConnectionEditorStore,
        onCloseMissingRecord: @escaping () -> Void,
        makePage: (@MainActor (ConnectionEditorPane) -> AnyView)? = nil
    ) {
        self.store = store
        self.onCloseMissingRecord = onCloseMissingRecord
        self.makePage = makePage ?? { AnyView(ConnectionEditorPaneView(store: store, pane: $0)) }
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("ConnectionEditorDetailViewController does not support NSCoder init")
    }

    override func loadView() {
        view = NSView()
    }

    var visitedPanes: Set<ConnectionEditorPane> {
        Set(paneHosts.keys)
    }

    func show(_ content: Content) {
        _ = view
        guard content != shownContent else { return }
        let shown: NSViewController
        switch content {
        case .pane(let pane):
            shown = paneHosts[pane] ?? makePaneHost(pane)
        case .recordMissing:
            shown = recordMissingHost ?? makeRecordMissingHost()
        }
        // Its own hosts only: a split item's accessory is also a child of the item's view controller.
        let hosts: [NSViewController] = Array(paneHosts.values) + [recordMissingHost].compactMap { $0 }
        for host in hosts where host !== shown && host.view.superview != nil {
            host.view.removeFromSuperview()
        }
        shown.view.frame = view.bounds
        shown.view.autoresizingMask = [.width, .height]
        if shown.view.superview !== view {
            view.addSubview(shown.view)
        }
        shownContent = content
    }

    func host(for pane: ConnectionEditorPane) -> NSViewController? {
        paneHosts[pane]
    }

    private func makePaneHost(_ pane: ConnectionEditorPane) -> NSHostingController<AnyView> {
        let host = NSHostingController(rootView: makePage(pane))
        install(host)
        paneHosts[pane] = host
        return host
    }

    private func makeRecordMissingHost() -> NSHostingController<ConnectionEditorRecordMissingView> {
        let host = NSHostingController(rootView: ConnectionEditorRecordMissingView(onClose: onCloseMissingRecord))
        install(host)
        recordMissingHost = host
        return host
    }

    private func install<Root: View>(_ host: NSHostingController<Root>) {
        // The pane fills a sized container; its fitting size must not become a required minimum of the editor.
        host.sizingOptions = []
        if #available(macOS 14.0, *) {
            // The editor's title belongs to its header; a pane's navigation title must not reach the window.
            host.sceneBridgingOptions = []
        }
        addChild(host)
    }
}
