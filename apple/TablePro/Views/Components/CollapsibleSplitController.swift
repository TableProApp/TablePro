//
//  CollapsibleSplitController.swift
//  TablePro
//

import AppKit

@MainActor
internal final class CollapsibleSplitController: ResizeCursorSplitViewController {
    nonisolated static let defaultTopMinimumThickness: CGFloat = 100
    nonisolated static let defaultBottomMinimumThickness: CGFloat = 150

    // What the bottom pane takes the first time it opens, before anyone has dragged the divider.
    nonisolated static let firstOpenShare: CGFloat = 0.58

    let topItem: NSSplitViewItem
    let bottomItem: NSSplitViewItem
    // AppKit owns the collapsed state as much as the owner does, so a user's change is reported, not snapped back.
    var onUserCollapseChange: ((Bool) -> Void)?

    private var lastCollapsedState: Bool
    private var collapseObservation: NSKeyValueObservation?
    private var isApplyingProgrammatically = false
    private var hasBottomHeight: Bool

    init(
        top: NSViewController,
        bottom: NSViewController,
        autosaveName: String,
        topMinimumThickness: CGFloat = defaultTopMinimumThickness,
        bottomMinimumThickness: CGFloat = defaultBottomMinimumThickness,
        isBottomCollapsed: Bool
    ) {
        topItem = NSSplitViewItem(viewController: top)
        topItem.minimumThickness = topMinimumThickness
        bottomItem = NSSplitViewItem(viewController: bottom)
        bottomItem.canCollapse = true
        bottomItem.minimumThickness = bottomMinimumThickness
        lastCollapsedState = isBottomCollapsed
        // A saved height at the minimum is what AppKit opened the pane at, not one somebody chose.
        let savedHeight = SplitViewAutosaveName.savedBottomHeight(autosaveName) ?? 0
        hasBottomHeight = savedHeight > bottomMinimumThickness
        super.init(nibName: nil, bundle: nil)

        splitView.isVertical = false
        splitView.dividerStyle = .thin
        addSplitViewItem(topItem)
        addSplitViewItem(bottomItem)

        // After the items are added; set earlier it does not record the divider, and adjustSubviews then resets it.
        splitView.autosaveName = SplitViewAutosaveName.current(autosaveName)

        collapseObservation = bottomItem.observe(\.isCollapsed, options: [.new]) { [weak self] observed, _ in
            nonisolated(unsafe) let observedItem = observed
            MainActor.assumeIsolated {
                guard let self, !self.isApplyingProgrammatically else { return }
                self.lastCollapsedState = observedItem.isCollapsed
                self.hasBottomHeight = self.hasBottomHeight || !observedItem.isCollapsed
                self.onUserCollapseChange?(observedItem.isCollapsed)
            }
        }

        // Assigned either way, so the owner's state wins over whatever the autosave record restored.
        bottomItem.isCollapsed = isBottomCollapsed
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func viewDidLayout() {
        super.viewDidLayout()
        guard !hasBottomHeight, !bottomItem.isCollapsed, firstOpenHeight > bottomItem.minimumThickness else { return }
        hasBottomHeight = true
        splitView.setPosition(splitView.bounds.height - splitView.dividerThickness - firstOpenHeight, ofDividerAt: 0)
    }

    private var firstOpenHeight: CGFloat {
        let height = splitView.bounds.height
        return min(height * Self.firstOpenShare, height - topItem.minimumThickness - splitView.dividerThickness)
    }

    func setBottomCollapsed(_ collapsed: Bool) {
        guard collapsed != lastCollapsedState else { return }
        lastCollapsedState = collapsed
        isApplyingProgrammatically = true
        defer { isApplyingProgrammatically = false }
        if collapsed || hasBottomHeight {
            bottomItem.animator().isCollapsed = collapsed
        } else {
            openBottomForTheFirstTime()
        }
    }

    // A pane nobody has sized has no height to return to, so AppKit opens it at its minimum, four rows of a result.
    // The minimum is what it animates to, so it is the first height until the pane is open.
    private func openBottomForTheFirstTime() {
        hasBottomHeight = true
        let minimum = bottomItem.minimumThickness
        bottomItem.minimumThickness = max(minimum, firstOpenHeight)
        NSAnimationContext.runAnimationGroup { _ in
            bottomItem.animator().isCollapsed = false
        } completionHandler: { [weak self] in
            MainActor.assumeIsolated {
                self?.bottomItem.minimumThickness = minimum
            }
        }
    }
}
