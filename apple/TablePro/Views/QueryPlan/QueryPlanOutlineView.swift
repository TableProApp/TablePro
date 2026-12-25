//
//  QueryPlanOutlineView.swift
//  TablePro
//
//  The plan as a real outline: labelled, resizable, sortable columns, keyboard navigation,
//  type-select and VoiceOver all come from NSOutlineView rather than being approximated.
//

import AppKit
import SwiftUI

struct QueryPlanOutlineView: NSViewRepresentable {
    let plan: QueryPlan
    let metric: QueryPlanBarMetric?
    @Binding var selectedNodeId: UUID?

    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor

    func makeCoordinator() -> QueryPlanOutlineCoordinator {
        QueryPlanOutlineCoordinator()
    }

    func makeNSView(context: Context) -> NSScrollView {
        let outlineView = QueryPlanOutline()
        outlineView.dataSource = context.coordinator
        outlineView.delegate = context.coordinator
        outlineView.style = .fullWidth
        outlineView.rowSizeStyle = .custom
        outlineView.rowHeight = 24
        outlineView.indentationPerLevel = 14
        outlineView.allowsMultipleSelection = false
        outlineView.allowsEmptySelection = true
        outlineView.usesAlternatingRowBackgroundColors = true
        outlineView.headerView = ThemeTableHeaderView()
        outlineView.allowsColumnResizing = true
        // Bumped when the magnitude column landed. Measured: with a saved layout from the
        // four-column era, AppKit restores the known columns in their saved order and appends
        // anything it has never seen, so the bar would have arrived stranded past Actual Time for
        // everyone who had ever resized a plan column. A new name starts from the declared order.
        outlineView.autosaveName = SplitViewAutosaveName.current("com.TablePro.queryPlanOutline.v2")
        // Without a name AppKit still saves, under "NSTableView Columns v3 (null)" in the standard domain.
        outlineView.autosaveTableColumns = outlineView.autosaveName != nil

        // Every EXPLAIN run mints fresh node identities, so persisted expansion would key off
        // items that no longer exist.
        outlineView.autosaveExpandedItems = false
        outlineView.setAccessibilityIdentifier("query-plan-outline")
        outlineView.setAccessibilityLabel(String(localized: "Plan"))

        context.coordinator.configureColumns(on: outlineView)
        outlineView.outlineTableColumn = outlineView.tableColumns.first
        context.coordinator.outlineView = outlineView
        outlineView.coordinator = context.coordinator
        outlineView.menu = makeMenu(coordinator: context.coordinator)

        let scrollView = NSScrollView()
        scrollView.documentView = outlineView
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.drawsBackground = false
        context.coordinator.attachThemeChrome(to: outlineView)

        context.coordinator.onSelect = { selectedNodeId = $0 }
        context.coordinator.update(
            plan: plan, metric: metric, differentiateWithoutColor: differentiateWithoutColor
        )
        return scrollView
    }

    func updateNSView(_ nsView: NSScrollView, context: Context) {
        context.coordinator.onSelect = { selectedNodeId = $0 }
        context.coordinator.update(
            plan: plan, metric: metric, differentiateWithoutColor: differentiateWithoutColor
        )
        context.coordinator.select(nodeId: selectedNodeId)
    }

    private func makeMenu(coordinator: QueryPlanOutlineCoordinator) -> NSMenu {
        let menu = NSMenu()
        menu.delegate = coordinator
        return menu
    }
}

// Routes the standard Copy command through the responder chain, so Cmd+C and Edit > Copy both
// reach the selected step instead of needing a hardcoded key handler.
@MainActor
final class QueryPlanOutline: NSOutlineView {
    weak var coordinator: QueryPlanOutlineCoordinator?

    override func accessibilityPerformShowMenu() -> Bool {
        showContextMenuForSelectedRow() || super.accessibilityPerformShowMenu()
    }

    override func keyDown(with event: NSEvent) {
        guard !interpretPageKey(event) else { return }
        super.keyDown(with: event)
    }

    // NSResponder implements neither, so neither calls super.
    override func scrollPageUp(_ sender: Any?) {
        enclosingScrollView?.pageUp(sender)
    }

    override func scrollPageDown(_ sender: Any?) {
        enclosingScrollView?.pageDown(sender)
    }

    @objc func copy(_ sender: Any?) {
        guard let node = coordinator?.clickedNode else { return }
        ClipboardService.shared.writeText(QueryPlanNodeSummary.text(for: node))
    }

    override func validateUserInterfaceItem(_ item: NSValidatedUserInterfaceItem) -> Bool {
        switch item.action {
        case #selector(expandAllRows(_:)), #selector(collapseAllRows(_:)):
            return coordinator?.canExpandRows ?? false
        default:
            return super.validateUserInterfaceItem(item)
        }
    }
}

extension QueryPlanOutline: OutlineExpansionCommandResponding {
    func expandAllRows(_ sender: Any?) {
        coordinator?.expandAll()
    }

    func collapseAllRows(_ sender: Any?) {
        coordinator?.collapseAll()
    }
}

extension QueryPlanOutlineCoordinator: NSMenuDelegate {
    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        guard clickedNode != nil else { return }

        menu.addItem(
            withTitle: String(localized: "Copy Node Details"), action: #selector(copyDetails), keyEquivalent: ""
        )
        menu.addItem(
            withTitle: String(localized: "Copy Operation"), action: #selector(copyOperation), keyEquivalent: ""
        )
        menu.addItem(.separator())
        menu.addItem(
            withTitle: String(localized: "Expand All"), action: #selector(expandAllItems), keyEquivalent: ""
        )
        menu.addItem(
            withTitle: String(localized: "Collapse All"), action: #selector(collapseAllItems), keyEquivalent: ""
        )

        for item in menu.items where item.action != nil {
            item.target = self
        }
    }

    @objc private func copyDetails() {
        guard let node = clickedNode else { return }
        ClipboardService.shared.writeText(QueryPlanNodeSummary.text(for: node))
    }

    @objc private func copyOperation() {
        guard let node = clickedNode else { return }
        ClipboardService.shared.writeText(node.operation)
    }

    @objc private func expandAllItems() {
        expandAll()
    }

    @objc private func collapseAllItems() {
        collapseAll()
    }
}
