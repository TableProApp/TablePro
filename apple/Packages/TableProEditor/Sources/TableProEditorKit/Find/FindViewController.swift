//
//  FindViewController.swift
//  TableProEditorKit
//

import AppKit

// The editor's outermost view, the one place that keeps the editor inside its own frame.
final class FindViewController: NSViewController {
    let childView: NSView

    init(childView: NSView) {
        self.childView = childView
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func loadView() { // swiftlint:disable:this prohibited_super_call
        // `super` looks for a nib on macOS 13 and raises (PlainControllerView).
        if #available(macOS 14.0, *) {
            super.loadView()
        } else {
            view = PlainControllerView.make()
        }

        // Nothing below this view clips: the gutter is a document-tall floating subview of the scroll view, and its
        // rows scrolled out of view would paint over whatever the host stacks above the editor.
        view.clipsToBounds = true
        view.addSubview(childView)

        NSLayoutConstraint.activate([
            childView.topAnchor.constraint(equalTo: view.topAnchor),
            childView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            childView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            childView.trailingAnchor.constraint(equalTo: view.trailingAnchor)
        ])
    }
}
