//
//  AccessoryBarController.swift
//  TablePro
//

import AppKit

// A bar of controls above a view controller's scrolling content. From macOS 26 it is the top accessory of the
// content's split item, where AppKit draws the automatic scroll edge under it; a SwiftUI `safeAreaBar` draws none under
// custom controls on macOS 27. Earlier systems stack the bar above the content.
@MainActor
final class AccessoryBarController: NSViewController {
    let content: NSViewController
    private let bar: NSView
    private var accessory: NSViewController?

    var isBarHidden = false {
        didSet { applyBarHidden() }
    }

    init(content: NSViewController, bar: NSView) {
        self.content = content
        self.bar = bar
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("AccessoryBarController does not support NSCoder init")
    }

    override func loadView() {
        let body: NSView
        if #available(macOS 26.0, *) {
            let accessory = NSSplitViewItemAccessoryViewController()
            accessory.view = bar
            let item = NSSplitViewItem(viewController: content)
            item.addTopAlignedAccessoryViewController(accessory)
            let split = NSSplitViewController()
            split.addSplitViewItem(item)
            addChild(split)
            self.accessory = accessory
            body = split.view
        } else {
            addChild(content)
            let stack = NSStackView(views: [bar, content.view])
            stack.orientation = .vertical
            stack.detachesHiddenViews = true
            NSLayoutConstraint.activate([
                bar.widthAnchor.constraint(equalTo: stack.widthAnchor),
                content.view.widthAnchor.constraint(equalTo: stack.widthAnchor),
            ])
            body = stack
        }
        let root = NSView()
        body.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(body)
        NSLayoutConstraint.activate([
            body.topAnchor.constraint(equalTo: root.topAnchor),
            body.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            body.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            body.bottomAnchor.constraint(equalTo: root.bottomAnchor),
        ])
        view = root
        applyBarHidden()
    }

    private func applyBarHidden() {
        guard isViewLoaded else { return }
        if #available(macOS 26.0, *), let accessory = accessory as? NSSplitViewItemAccessoryViewController {
            accessory.isHidden = isBarHidden
        } else {
            bar.isHidden = isBarHidden
        }
    }
}
