//
//  WorkspacePaneHost.swift
//  TablePro
//

import AppKit

// One connection's pane at a time, for a split item or the tab bar, whose controller cannot be swapped once installed.
// It publishes no size of its own (#1872); `WorkspacePanes` keeps every pane at `sizingOptions = []`.
@MainActor
internal final class WorkspacePaneHost: NSViewController {
    private(set) var shown: NSViewController?

    override internal func loadView() {
        view = PaneContainerView()
    }

    // `NSViewController` tells only the immediate parent, so a pane's preferred size is passed on.
    override internal func preferredContentSizeDidChange(for viewController: NSViewController) {
        super.preferredContentSizeDidChange(for: viewController)
        guard viewController === shown else { return }
        preferredContentSize = viewController.preferredContentSize
    }

    // Below every pane the container shows, so a swap between panes never uncovers the window.
    internal func installBackdrop(_ backdrop: NSView) {
        backdrop.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(backdrop, positioned: .below, relativeTo: nil)
        NSLayoutConstraint.activate([
            backdrop.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            backdrop.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            backdrop.topAnchor.constraint(equalTo: view.topAnchor),
            backdrop.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
    }

    internal func show(_ controller: NSViewController?) {
        guard shown !== controller else { return }

        if let outgoing = shown {
            outgoing.view.removeFromSuperview()
            outgoing.removeFromParent()
        }
        shown = controller

        guard let controller else {
            preferredContentSize = .zero
            return
        }
        addChild(controller)
        preferredContentSize = controller.preferredContentSize
        let pane = controller.view
        pane.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(pane)
        NSLayoutConstraint.activate([
            pane.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            pane.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            pane.topAnchor.constraint(equalTo: view.topAnchor),
            pane.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
    }

    // A kept child would hold the closing connection's coordinator, which leaves the registry only on deinit.
    internal func discardIfShowing(_ controller: NSViewController) {
        guard shown === controller else { return }
        show(nil)
    }
}

// A window names a pane container its initial first responder (`MainSplitViewController.initialFirstResponderContainer`)
// so the tab content can take the first focus once SwiftUI builds it. The container refuses focus, and AppKit's
// first-show pick then walks on to the next key view, the sidebar filter of a window that opens already connected.
// Naming none until the window is on screen stops that walk; once it is, Tab from the empty window follows the loop.
private final class PaneContainerView: NSView {
    override var nextValidKeyView: NSView? {
        guard window?.isVisible == true else { return nil }
        return super.nextValidKeyView
    }
}
