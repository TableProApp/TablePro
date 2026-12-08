//
//  AccessoryBarController.swift
//  TablePro
//

import AppKit

// A bar of controls above a view controller's scrolling content, in a split view of its own.
@MainActor
final class AccessoryBarController: NSViewController {
    let content: NSViewController
    private let topBar: SplitItemTopBar

    var isBarHidden = false {
        didSet { topBar.setHidden(isBarHidden, animated: false) }
    }

    init(content: NSViewController, bar: NSView) {
        self.content = content
        let holder = NSViewController()
        holder.view = bar
        topBar = SplitItemTopBar(content: content, bar: holder) { NSSplitViewItem(viewController: $0) }
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("AccessoryBarController does not support NSCoder init")
    }

    override func loadView() {
        let split = NSSplitViewController()
        split.addSplitViewItem(topBar.item)
        addChild(split)
        let body = split.view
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
    }
}

// The one fallback for a bar over a split item's content. From macOS 26 it is the item's top accessory, where AppKit
// draws the automatic scroll edge under it and insets the content; a SwiftUI `safeAreaBar` draws none under custom
// controls on macOS 27. Earlier systems stack the bar above the content, on the backdrop when one is given.
@MainActor
final class SplitItemTopBar {
    let item: NSSplitViewItem
    private let bar: NSViewController
    private let accessory: NSViewController?

    init(
        content: NSViewController,
        bar: NSViewController,
        backdrop: NSView? = nil,
        makeItem: (NSViewController) -> NSSplitViewItem
    ) {
        self.bar = bar
        if #available(macOS 26.0, *) {
            let accessory = NSSplitViewItemAccessoryViewController()
            accessory.view = NSView()
            accessory.addChild(bar)
            SplitItemTopBarColumn.pin(bar.view, in: accessory.view, top: accessory.view.topAnchor)
            // The content keeps its own item, so `splitViewItem(for:)` still finds it.
            item = makeItem(backdrop.map { SplitItemTopBarColumn(content: content, backdrop: $0) } ?? content)
            item.addTopAlignedAccessoryViewController(accessory)
            self.accessory = accessory
        } else {
            let column = SplitItemTopBarColumn(content: content, backdrop: backdrop)
            column.stack(bar)
            item = makeItem(column)
            accessory = nil
        }
    }

    var isHidden: Bool {
        if #available(macOS 26.0, *), let accessory = accessory as? NSSplitViewItemAccessoryViewController {
            return accessory.isHidden
        }
        return bar.view.isHidden
    }

    // `hidden` collapses the accessory to no height without removing it, so the bar's views stay built.
    func setHidden(_ hidden: Bool, animated: Bool) {
        guard hidden != isHidden else { return }
        guard #available(macOS 26.0, *), let accessory = accessory as? NSSplitViewItemAccessoryViewController else {
            bar.view.isHidden = hidden
            return
        }
        guard animated else {
            accessory.isHidden = hidden
            return
        }
        NSAnimationContext.runAnimationGroup { context in
            context.allowsImplicitAnimation = true
            accessory.animator().isHidden = hidden
        }
    }
}

// Holds the backdrop under the whole column, so before macOS 26 it reaches under the stacked bar as well.
@MainActor
private final class SplitItemTopBarColumn: NSViewController {
    private let content: NSViewController
    private let backdrop: NSView?
    private var bar: NSViewController?

    init(content: NSViewController, backdrop: NSView?) {
        self.content = content
        self.backdrop = backdrop
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("SplitItemTopBarColumn does not support NSCoder init")
    }

    func stack(_ bar: NSViewController) {
        self.bar = bar
    }

    override func loadView() {
        let root = NSView()
        if let backdrop {
            Self.pin(backdrop, in: root, top: root.topAnchor)
        }
        addChild(content)
        guard let bar else {
            Self.pin(content.view, in: root, top: root.topAnchor)
            view = root
            return
        }
        addChild(bar)
        let stack = NSStackView(views: [bar.view, content.view])
        stack.orientation = .vertical
        stack.spacing = 0
        stack.detachesHiddenViews = true
        NSLayoutConstraint.activate([
            bar.view.widthAnchor.constraint(equalTo: stack.widthAnchor),
            content.view.widthAnchor.constraint(equalTo: stack.widthAnchor),
        ])
        // Below the toolbar, where a split item's accessory sits from macOS 26.
        Self.pin(stack, in: root, top: root.safeAreaLayoutGuide.topAnchor)
        view = root
    }

    static func pin(_ child: NSView, in root: NSView, top: NSLayoutYAxisAnchor) {
        child.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(child)
        NSLayoutConstraint.activate([
            child.topAnchor.constraint(equalTo: top),
            child.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            child.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            child.bottomAnchor.constraint(equalTo: root.bottomAnchor),
        ])
    }
}
