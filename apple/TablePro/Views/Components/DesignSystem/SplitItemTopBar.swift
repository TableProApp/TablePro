//
//  SplitItemTopBar.swift
//  TablePro
//

import AppKit

// The one fallback for a bar over the content of a split item of the window's own split view. From macOS 26 it is the
// item's top accessory, where AppKit draws the automatic scroll edge under it and insets the content; a SwiftUI
// `safeAreaBar` draws none under custom controls on macOS 27. Earlier systems stack the bar above the content, on the
// backdrop when one is given. A nested split view's item backs an accessory with the hard edge, an opaque band.
@MainActor
final class SplitItemTopBar {
    let item: NSSplitViewItem
    private let bar: NSViewController
    private let accessory: NSViewController?
    // A second bar under the first, as notices about the whole column are.
    private let lowerBar: NSViewController?
    private let lowerAccessory: NSViewController?
    private var visibilityChange = 0

    // Before macOS 26 the bar is stacked over the content: no accessory insets it and no scroll edge marks where it
    // ends, so the bar brings its own margins and line.
    nonisolated static var stacksBar: Bool {
        if #available(macOS 26.0, *) { return false }
        return true
    }

    init(
        content: NSViewController,
        bar: NSViewController,
        lowerBar: NSViewController? = nil,
        backdrop: NSView? = nil,
        blendsIntoItem: Bool = false,
        makeItem: (NSViewController) -> NSSplitViewItem
    ) {
        self.bar = bar
        self.lowerBar = lowerBar
        if #available(macOS 26.0, *) {
            let accessory = Self.accessory(holding: bar)
            // The automatic edge fills the bar with the window's background, a white band across an inspector's material.
            if blendsIntoItem, #available(macOS 26.1, *) {
                accessory.preferredScrollEdgeEffectStyle = .soft
            }
            // The content keeps its own item, so `splitViewItem(for:)` still finds it.
            item = makeItem(backdrop.map { SplitItemTopBarColumn(content: content, backdrop: $0) } ?? content)
            item.addTopAlignedAccessoryViewController(accessory)
            self.accessory = accessory
            if let lowerBar {
                let lower = Self.accessory(holding: lowerBar)
                lower.isHidden = true
                item.addTopAlignedAccessoryViewController(lower)
                lowerAccessory = lower
            } else {
                lowerAccessory = nil
            }
        } else {
            let column = SplitItemTopBarColumn(content: content, backdrop: backdrop)
            column.stack(bar, lowerBar)
            item = makeItem(column)
            accessory = nil
            lowerAccessory = nil
        }
    }

    @available(macOS 26.0, *)
    private static func accessory(holding bar: NSViewController) -> NSSplitViewItemAccessoryViewController {
        let accessory = NSSplitViewItemAccessoryViewController()
        accessory.view = NSView()
        accessory.addChild(bar)
        SplitItemTopBarColumn.pin(bar.view, in: accessory.view, top: accessory.view.topAnchor)
        return accessory
    }

    func setLowerBarHidden(_ hidden: Bool) {
        guard let lowerBar else { return }
        if #available(macOS 26.0, *), let lower = lowerAccessory as? NSSplitViewItemAccessoryViewController {
            if lower.isHidden != hidden { lower.isHidden = hidden }
            return
        }
        lowerBar.view.isHidden = hidden
    }

    var isHidden: Bool {
        if #available(macOS 26.0, *), let accessory = accessory as? NSSplitViewItemAccessoryViewController {
            return accessory.isHidden
        }
        return bar.view.isHidden
    }

    // `hidden` collapses the accessory to no height without removing it, so the bar's views stay built. Collapsed,
    // they would stay in the accessibility tree, so the bar itself hides once the accessory has closed.
    func setHidden(_ hidden: Bool, animated: Bool) {
        guard hidden != isHidden else { return }
        guard #available(macOS 26.0, *), let accessory = accessory as? NSSplitViewItemAccessoryViewController else {
            bar.view.isHidden = hidden
            return
        }
        visibilityChange += 1
        if !hidden { bar.view.isHidden = false }
        guard animated else {
            accessory.isHidden = hidden
            bar.view.isHidden = hidden
            return
        }
        let change = visibilityChange
        NSAnimationContext.runAnimationGroup { context in
            context.allowsImplicitAnimation = true
            accessory.animator().isHidden = hidden
        } completionHandler: { [weak self] in
            guard let self, hidden, self.visibilityChange == change else { return }
            self.bar.view.isHidden = true
        }
    }
}

// Holds the backdrop under the whole column, so before macOS 26 it reaches under the stacked bar as well.
@MainActor
private final class SplitItemTopBarColumn: NSViewController {
    private let content: NSViewController
    private let backdrop: NSView?
    private var bar: NSViewController?
    private var lowerBar: NSViewController?

    init(content: NSViewController, backdrop: NSView?) {
        self.content = content
        self.backdrop = backdrop
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("SplitItemTopBarColumn does not support NSCoder init")
    }

    func stack(_ bar: NSViewController, _ lowerBar: NSViewController? = nil) {
        self.bar = bar
        self.lowerBar = lowerBar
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
        lowerBar.map(addChild)
        let views = [bar.view] + [lowerBar?.view].compactMap { $0 } + [content.view]
        let stack = NSStackView(views: views)
        stack.orientation = .vertical
        stack.spacing = 0
        stack.detachesHiddenViews = true
        NSLayoutConstraint.activate(views.map { $0.widthAnchor.constraint(equalTo: stack.widthAnchor) })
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
