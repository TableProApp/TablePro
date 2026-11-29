// A relationship is selected by clicking its curve, so the hit test has to follow the route the
// renderer draws rather than the straight line between the two tables.

import AppKit
@testable import TablePro
import Testing

@MainActor
struct ERDiagramEdgeHitTests {
    private let left = UUID()
    private let right = UUID()

    private var nodeRects: [UUID: CGRect] {
        [
            left: CGRect(x: 0, y: 0, width: 200, height: 100),
            right: CGRect(x: 400, y: 0, width: 200, height: 100)
        ]
    }

    private var nodeIndex: [CatalogName: UUID] {
        ["orders": left, "customers": right]
    }

    private func edge() -> EREdge {
        EREdge(
            id: UUID(),
            fkName: "fk_orders_customer_id",
            fromTable: "orders",
            toTable: "customers",
            columns: [ERColumnPair(from: "customer_id", to: "id")],
            cardinality: .manyToOne
        )
    }

    @Test("A point on the drawn curve hits its edge, and a point beside it does not")
    func hitFollowsTheDrawnCurve() {
        let edge = edge()

        let routes = ERDiagramEdgeRenderer.routes(edges: [edge], nodeRects: nodeRects, nodeIndex: nodeIndex)
        let onCurve = ERDiagramEdgeRenderer.edgeId(at: CGPoint(x: 300, y: 50), tolerance: 5, in: routes)
        let beside = ERDiagramEdgeRenderer.edgeId(at: CGPoint(x: 300, y: 70), tolerance: 5, in: routes)

        #expect(onCurve == edge.id)
        #expect(beside == nil)
    }

    @Test("The route the hit test reads is the one the renderer strokes")
    func routeMatchesTheRenderedPorts() throws {
        let route = try #require(
            ERDiagramEdgeRenderer.routes(edges: [edge()], nodeRects: nodeRects, nodeIndex: nodeIndex).first
        )

        #expect(route.path.boundingBoxOfPath.minX == 200)
        #expect(route.path.boundingBoxOfPath.maxX == 400)
        #expect(!route.markers.isEmpty)
    }

    @Test("Where two lines cross, the selected one is drawn on top and so is the one a click reaches")
    func selectedLineWinsAtACrossing() {
        let height = ERDiagramLayout.estimateHeight(columnCount: 2)
        let rects: [UUID: CGRect] = [
            left: CGRect(x: 0, y: 0, width: 200, height: height),
            right: CGRect(x: 400, y: 0, width: 200, height: height)
        ]
        let down = EREdge(
            id: UUID(), fkName: "fk_down", fromTable: "orders", toTable: "customers",
            columns: [ERColumnPair(from: "a", to: "b")], cardinality: .manyToOne
        )
        let up = EREdge(
            id: UUID(), fkName: "fk_up", fromTable: "orders", toTable: "customers",
            columns: [ERColumnPair(from: "b", to: "a")], cardinality: .manyToOne
        )
        let routes = ERDiagramEdgeRenderer.routes(
            edges: [down, up], nodeRects: rects, nodeIndex: nodeIndex, columnsByNode: [left: ["a", "b"], right: ["a", "b"]]
        )
        let rowA = ERDiagramLayout.rowRect(at: 0, in: rects[left] ?? .zero).midY
        let rowB = ERDiagramLayout.rowRect(at: 1, in: rects[left] ?? .zero).midY
        let crossing = CGPoint(x: 300, y: (rowA + rowB) / 2)

        #expect(ERDiagramEdgeRenderer.edgeId(at: crossing, tolerance: 2, in: routes) == up.id)
        #expect(ERDiagramEdgeRenderer.edgeId(at: crossing, tolerance: 2, in: routes, selectedEdgeId: down.id) == down.id)
    }

    @Test("A click where two lines cross takes the hovered one, which is drawn on top")
    func clickAtACrossingTakesTheHoveredLine() throws {
        let height = ERDiagramLayout.estimateHeight(columnCount: 2)
        let columns = ["a", "b"].map {
            ERColumnDisplay(id: $0, name: $0, dataType: "integer", isPrimaryKey: false, isForeignKey: true, isNullable: true)
        }
        let orders = ERTableNode(id: left, tableName: "orders", columns: columns, displayColumns: columns, clusterId: nil)
        let customers = ERTableNode(id: right, tableName: "customers", columns: columns, displayColumns: columns, clusterId: nil)
        let rects: [UUID: CGRect] = [
            left: CGRect(x: 0, y: 0, width: 200, height: height),
            right: CGRect(x: 400, y: 0, width: 200, height: height)
        ]
        let down = EREdge(
            id: UUID(), fkName: "fk_down", fromTable: "orders", toTable: "customers",
            columns: [ERColumnPair(from: "a", to: "b")], cardinality: .manyToOne
        )
        let up = EREdge(
            id: UUID(), fkName: "fk_up", fromTable: "orders", toTable: "customers",
            columns: [ERColumnPair(from: "b", to: "a")], cardinality: .manyToOne
        )
        let size = CGSize(width: 700, height: 300)
        let window = NSWindow(contentRect: CGRect(origin: .zero, size: size), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let view = ERDiagramSceneView(frame: CGRect(origin: .zero, size: size))
        window.contentView = view
        view.scene = ERDiagramScene(nodes: [orders, customers], edges: [down, up], nodeRects: rects, nodeIndex: nodeIndex, size: size)
        var selected: [UUID?] = []
        var actions = ERDiagramCanvasActions(
            nodeAt: { point in rects.first { $0.value.contains(point) }?.key },
            select: { _ in },
            beginDrag: { _ in },
            updateDrag: { _, _ in },
            endDrag: {},
            scrollBy: { _ in },
            copyImage: {}
        )
        actions.selectEdge = { selected.append($0) }
        view.actions = actions

        let rowA = ERDiagramLayout.rowRect(at: 0, in: rects[left] ?? .zero).midY
        let rowB = ERDiagramLayout.rowRect(at: 1, in: rects[left] ?? .zero).midY
        func event(_ type: NSEvent.EventType, at point: CGPoint) throws -> NSEvent {
            try #require(NSEvent.mouseEvent(
                with: type, location: view.convert(point, to: nil), modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            ))
        }
        let crossing = CGPoint(x: 300, y: (rowA + rowB) / 2)
        view.mouseMoved(with: try event(.mouseMoved, at: CGPoint(x: 203, y: rowA)))
        view.mouseMoved(with: try event(.mouseMoved, at: crossing))
        view.mouseDown(with: try event(.leftMouseDown, at: crossing))
        view.mouseUp(with: try event(.leftMouseUp, at: crossing))
        window.orderOut(nil)

        #expect(selected == [down.id])
    }
}
