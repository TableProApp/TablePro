//
//  QueryPlanDiagramCanvasView.swift
//  TablePro
//
//  The plan diagram's document view. SwiftUI draws the steps and arrows; this view owns every
//  click, key, menu and accessibility element on them. The selected step's details are in the
//  window's inspector.
//
//  SwiftUI inside a magnified scroll view hit-tests in unscaled space: measured on macOS 27, at 50%
//  a click on a step's drawn centre missed it, and a click on empty canvas twice as far from the
//  origin selected that step. The layout's own rects, hit-tested through
//  `convert(_:from:)`, which accounts for the clip view's scale, find the step under the pointer at
//  every zoom.
//

import AppKit
import SwiftUI

final class QueryPlanDiagramCanvasView: NSView {
    private(set) var planLayout: QueryPlanDiagramLayout?
    private(set) var selectedNodeId: UUID?
    private var select: ((UUID?) -> Void)?

    /// Renders the export copy of the plan, which the SwiftUI view owns, onto the pasteboard.
    var copyImage: (() -> Void)?

    private var drawingHost: QueryPlanDiagramDrawingHost?
    private var nodeElements: [QueryPlanDiagramNodeElement] = []
    private var pressedNodeId: UUID?

    override nonisolated var isFlipped: Bool { true }

    /// Taking focus on a click is what puts the plan's scroll view on the responder chain, so View >
    /// Zoom In and Edit > Copy act on the plan instead of on the editor above it.
    override var acceptsFirstResponder: Bool { true }

    @objc func copy(_ sender: Any?) {
        copyImage?()
    }

    func update(layout: QueryPlanDiagramLayout, selectedNodeId: UUID?, select: @escaping (UUID?) -> Void) {
        let isNewPlan = self.planLayout?.nodes.map(\.id) != layout.nodes.map(\.id)
        self.planLayout = layout
        self.selectedNodeId = selectedNodeId
        self.select = select

        showDrawing(QueryPlanDiagramDrawing(layout: layout, selectedNodeId: selectedNodeId))
        if isNewPlan {
            rebuildNodeElements(for: layout)
        }
        nodeElements.forEach { $0.setAccessibilitySelected($0.nodeId == selectedNodeId) }
    }

    /// Paint order: the step drawn last is the one on top.
    func nodeId(at point: CGPoint) -> UUID? {
        planLayout?.nodes.last { $0.rect.contains(point) }?.id
    }

    // Writing the selection it already holds would redraw for nothing.
    func selectNode(_ nodeId: UUID) {
        guard nodeId != selectedNodeId else { return }
        select?(nodeId)
        if let rect = planLayout?.nodes.first(where: { $0.id == nodeId })?.rect {
            scrollToVisible(rect)
        }
    }

    // MARK: - Keyboard

    override func keyDown(with event: NSEvent) {
        interpretKeyEvents([event])
    }

    override func moveUp(_ sender: Any?) {
        move(.parent)
    }

    override func moveDown(_ sender: Any?) {
        move(.firstChild)
    }

    override func moveLeft(_ sender: Any?) {
        move(.previousSibling)
    }

    override func moveRight(_ sender: Any?) {
        move(.nextSibling)
    }

    override func cancelOperation(_ sender: Any?) {
        guard selectedNodeId != nil else { return }
        select?(nil)
    }

    private func move(_ move: QueryPlanStepMove) {
        guard let target = planLayout?.step(from: selectedNodeId, moving: move) else {
            NSSound.beep()
            return
        }
        selectNode(target)
    }

    // MARK: - Drawing

    private func showDrawing(_ drawing: QueryPlanDiagramDrawing) {
        if let drawingHost {
            drawingHost.rootView = drawing
            return
        }
        let host = QueryPlanDiagramDrawingHost(rootView: drawing)
        host.sizingOptions = []
        host.frame = bounds
        host.autoresizingMask = [.width, .height]
        addSubview(host, positioned: .below, relativeTo: nil)
        drawingHost = host
    }

    private func rebuildNodeElements(for layout: QueryPlanDiagramLayout) {
        nodeElements = layout.nodes.map { positioned in
            let element = QueryPlanDiagramNodeElement()
            element.configure(
                nodeId: positioned.id,
                rect: positioned.rect,
                label: QueryPlanNodeSummary.accessibilityLabel(for: positioned.node),
                canvas: self
            )
            return element
        }
    }

    // MARK: - Pointer

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        pressedNodeId = nodeId(at: convert(event.locationInWindow, from: nil))
    }

    /// A click commits on release over the step it pressed, the contract the SwiftUI tap kept.
    override func mouseUp(with event: NSEvent) {
        guard let pressed = pressedNodeId else { return }
        pressedNodeId = nil
        guard nodeId(at: convert(event.locationInWindow, from: nil)) == pressed else { return }
        selectNode(pressed)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        guard let nodeId = nodeId(at: convert(event.locationInWindow, from: nil)) else { return nil }
        return contextMenu(forNode: nodeId)
    }

    func contextMenu(forNode nodeId: UUID) -> NSMenu? {
        guard let node = planLayout?.nodes.first(where: { $0.id == nodeId })?.node else { return nil }
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.addItem(ClosureMenuTarget.item(title: String(localized: "Copy Operation")) {
            ClipboardService.shared.writeText(node.operation)
        })
        menu.addItem(ClosureMenuTarget.item(title: String(localized: "Copy Node Details")) {
            ClipboardService.shared.writeText(QueryPlanNodeSummary.text(for: node))
        })
        return menu
    }

    func showContextMenu(forNode nodeId: UUID) {
        guard let menu = contextMenu(forNode: nodeId),
              let rect = planLayout?.nodes.first(where: { $0.id == nodeId })?.rect else { return }
        menu.popUp(positioning: nil, at: CGPoint(x: rect.minX, y: rect.maxY), in: self)
    }

    // MARK: - Accessibility

    override func isAccessibilityElement() -> Bool { true }

    override func accessibilityRole() -> NSAccessibility.Role? { .layoutArea }

    override func accessibilityLabel() -> String? {
        QueryPlanViewMode.diagram.title
    }

    override func accessibilityChildren() -> [Any]? {
        nodeElements
    }

    override func accessibilitySelectedChildren() -> [Any]? {
        nodeElements.filter { $0.nodeId == selectedNodeId }
    }

    /// The point arrives in screen coordinates.
    override func accessibilityHitTest(_ point: NSPoint) -> Any? {
        guard let window else { return self }
        let local = convert(window.convertPoint(fromScreen: point), from: nil)
        guard let nodeId = nodeId(at: local) else { return self }
        return nodeElements.first { $0.nodeId == nodeId } ?? self
    }
}

/// One per plan step, published by the canvas rather than mounted as a view. A view that takes no
/// clicks cannot be found by a pointer query from another process: measured, XCUITest reported
/// every step view as not hittable while the ER diagram's elements, built this way, were. So
/// VoiceOver's pointer and Accessibility Inspector reach a step through this element instead.
///
/// Nothing here is `@MainActor`, because AppKit declares these overrides without isolation. Every
/// call still arrives on the main thread, which is what the unchecked conformance and the
/// `assumeIsolated` hops rest on, the same as `ERDiagramNodeElement`. The hops capture only the
/// canvas, which is main-actor isolated, and the step's id, never the element itself.
final class QueryPlanDiagramNodeElement: NSAccessibilityElement, @unchecked Sendable {
    private(set) var nodeId = UUID()
    private var rect: CGRect = .zero
    private weak var canvas: QueryPlanDiagramCanvasView?

    func configure(nodeId: UUID, rect: CGRect, label: String, canvas: QueryPlanDiagramCanvasView) {
        self.nodeId = nodeId
        self.rect = rect
        self.canvas = canvas
        setAccessibilityRole(.button)
        setAccessibilityLabel(label)
        setAccessibilityParent(canvas)
    }

    /// Computed on demand from the canvas, so it answers correctly at every magnification and
    /// scroll offset with nothing to invalidate.
    override func accessibilityFrame() -> NSRect {
        guard let canvas else { return .zero }
        return NSAccessibility.screenRect(fromView: canvas, rect: rect)
    }

    override func accessibilityPerformPress() -> Bool {
        guard let canvas else { return false }
        let nodeId = nodeId
        return MainActor.assumeIsolated {
            canvas.selectNode(nodeId)
            return true
        }
    }

    override func accessibilityPerformShowMenu() -> Bool {
        guard let canvas else { return false }
        let nodeId = nodeId
        return MainActor.assumeIsolated {
            canvas.showContextMenu(forNode: nodeId)
            return true
        }
    }
}

/// Draws and nothing else: clicks go to the canvas under it, and its SwiftUI tree publishes nothing
/// to accessibility, where the canvas's own step elements stand in for it.
final class QueryPlanDiagramDrawingHost: NSHostingView<QueryPlanDiagramDrawing> {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func isAccessibilityElement() -> Bool { false }

    override func accessibilityChildren() -> [Any]? { [] }
}
