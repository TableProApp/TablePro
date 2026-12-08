//
//  NavigationSidebarViewController.swift
//  TablePro
//

import AppKit
import SwiftUI

@MainActor
internal final class NavigationSidebarViewController: NSViewController {
    internal static let objectBrowserMinimumThickness: CGFloat = 280

    internal let railController: WorkspaceRailViewController
    internal let objectBrowser: SidebarContainerViewController

    internal var onRailWidthChange: (() -> Void)?

    private let splitController = NSSplitViewController()
    private let railItem: NSSplitViewItem
    private let browserItem: NSSplitViewItem

    internal private(set) var isRailVisible = false

    private var isRevealingRail = false
    private var revealGeneration = 0

    internal init() {
        let railController = WorkspaceRailViewController()
        let objectBrowser = SidebarContainerViewController(placesFilterBarInSplitItem: true)
        self.railController = railController
        self.objectBrowser = objectBrowser
        self.railItem = NSSplitViewItem(viewController: railController)
        self.browserItem = NSSplitViewItem(viewController: objectBrowser)
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("NavigationSidebarViewController does not support NSCoder init")
    }

    override func loadView() {
        view = NSView()
        // On the pane root and not the split below it, so it reaches the titlebar band too.
        let backdrop = SplitItemBackdrop.makeView()
        backdrop.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(backdrop)
        NSLayoutConstraint.activate([
            backdrop.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            backdrop.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            backdrop.topAnchor.constraint(equalTo: view.topAnchor),
            backdrop.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])

        _ = railController.view
        railController.isStripShown = false
        railController.refreshLayoutIfNeeded()
        railController.onWidthChange = { [weak self] in
            guard let self, !self.isRevealingRail else { return }
            self.onRailWidthChange?()
        }
        railItem.minimumThickness = railController.currentLayout.minimumWidth
        railItem.maximumThickness = WorkspaceRailMetrics.maximumWidth
        railItem.holdingPriority = .splitPaneHolding
        railItem.canCollapse = false
        browserItem.minimumThickness = Self.objectBrowserMinimumThickness
        browserItem.holdingPriority = .defaultLow
        if #available(macOS 26.0, *), let filterBar = objectBrowser.bottomAccessory {
            browserItem.addBottomAlignedAccessoryViewController(filterBar)
        }

        let splitView = splitController.splitView
        splitView.isVertical = true
        splitView.dividerStyle = .thin
        splitController.addSplitViewItem(railItem)
        splitController.addSplitViewItem(browserItem)
        splitView.autosaveName = SplitViewAutosaveName.current(SplitViewAutosaveName.workspaceRail)

        addChild(splitController)
        let split = splitController.view
        split.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(split)
        NSLayoutConstraint.activate([
            split.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            split.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            split.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            split.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])

        railItem.isCollapsed = true
    }

    internal var railAllowance: CGFloat {
        guard isRailVisible, !isRevealingRail else { return 0 }
        return railWidth + splitController.splitView.dividerThickness
    }

    private var railWidth: CGFloat {
        min(max(railController.view.frame.width, railItem.minimumThickness), railItem.maximumThickness)
    }

    internal func applyRailLayout() {
        railItem.minimumThickness = railController.currentLayout.minimumWidth
    }

    internal func setRailVisible(_ visible: Bool, animated: Bool, alongside: (@MainActor () -> Void)? = nil) {
        guard isRailVisible != visible else { return }
        isRailVisible = visible
        railController.isStripShown = visible
        finishReveal()
        if !visible {
            handKeyboardOnFromRail()
        }
        guard animated, view.window != nil else {
            alongside?()
            railItem.isCollapsed = !visible
            return
        }
        guard visible else {
            NSAnimationContext.runAnimationGroup { context in
                context.duration = Self.animationDuration
                alongside?()
                railItem.animator().isCollapsed = true
            }
            return
        }
        revealRail(then: alongside)
    }

    private func revealRail(then alongside: (@MainActor () -> Void)?) {
        railItem.minimumThickness = railWidth
        isRevealingRail = true
        revealGeneration += 1
        let generation = revealGeneration
        NSAnimationContext.runAnimationGroup { context in
            context.duration = Self.animationDuration
            railItem.animator().isCollapsed = false
        } completionHandler: { [weak self] in
            guard let self, self.revealGeneration == generation, self.isRevealingRail else { return }
            self.finishReveal()
            alongside?()
        }
    }

    private func finishReveal() {
        guard isRevealingRail else { return }
        isRevealingRail = false
        applyRailLayout()
    }

    private static let animationDuration: TimeInterval = 0.15

    private func handKeyboardOnFromRail() {
        guard let window = view.window,
              let responder = window.firstResponder as? NSView,
              responder.isDescendant(of: railController.view)
        else { return }
        window.selectKeyView(following: responder)
        guard let next = window.firstResponder as? NSView, next.isDescendant(of: railController.view) else { return }
        window.makeFirstResponder(nil)
    }
}
