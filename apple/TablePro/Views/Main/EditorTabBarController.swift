//
//  EditorTabBarController.swift
//  TablePro
//

import AppKit

// The content column's top bar: one per window, showing the selected connection's strip.
@MainActor
internal final class EditorTabBarController: NSViewController {
    private let paneHost = WorkspacePaneHost()
    private let style: EditorTabStripStyle

    internal init(style: EditorTabStripStyle = .current) {
        self.style = style
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    internal required init?(coder: NSCoder) {
        fatalError("EditorTabBarController does not support NSCoder init")
    }

    override internal func loadView() {
        let band = NSView()
        view = band
        addChild(paneHost)
        let hosted = paneHost.view
        hosted.translatesAutoresizingMaskIntoConstraints = false
        band.addSubview(hosted)
        NSLayoutConstraint.activate([
            band.heightAnchor.constraint(equalToConstant: style.bandHeight),
            hosted.leadingAnchor.constraint(equalTo: band.leadingAnchor),
            hosted.trailingAnchor.constraint(equalTo: band.trailingAnchor),
            hosted.topAnchor.constraint(equalTo: band.topAnchor),
            hosted.bottomAnchor.constraint(equalTo: band.bottomAnchor),
        ])
    }

    internal var shownStrip: EditorTabStripPaneController? {
        paneHost.shown as? EditorTabStripPaneController
    }

    internal func show(_ controller: EditorTabStripPaneController?) {
        _ = view
        paneHost.show(controller)
    }

    // Before the bar collapses, so the name being typed is kept and focus leaves a view no one can see.
    internal func endEditing() {
        // Ended by the strip, which gives focus back to where the edit took it from rather than to the window.
        shownStrip?.stripView.endRename(commit: true)
        guard isViewLoaded,
              let window = view.window,
              let responder = window.firstResponder as? NSView,
              responder.isDescendant(of: view)
        else { return }
        window.makeFirstResponder(nil)
    }
}
