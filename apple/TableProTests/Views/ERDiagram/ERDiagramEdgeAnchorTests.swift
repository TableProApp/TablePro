// A relationship line used to leave a table at a port spread along its border by edge count, so
// nothing on the canvas said which columns joined. These pin each end to its rows.

import AppKit
@testable import TablePro
import Testing

@MainActor
struct ERDiagramEdgeAnchorTests {
    private let orders = UUID()
    private let customers = UUID()

    private let orderColumns = ["id", "customer_id", "billing_customer_id", "status"]
    private let customerColumns = ["id", "email", "region_id", "tenant_id"]

    private var nodeIndex: [CatalogName: UUID] {
        ["orders": orders, "customers": customers]
    }

    private func rect(x: CGFloat, y: CGFloat) -> CGRect {
        CGRect(x: x, y: y, width: ERDiagramLayout.nodeWidth, height: ERDiagramLayout.estimateHeight(columnCount: 4))
    }

    private func edge(_ pairs: [(String, String)], name: String = "fk_orders_customer") -> EREdge {
        EREdge(
            id: UUID(),
            fkName: name,
            fromTable: "orders",
            toTable: "customers",
            columns: pairs.map { ERColumnPair(from: $0.0, to: $0.1) },
            cardinality: .manyToOne
        )
    }

    private func route(
        _ edge: EREdge,
        orders ordersRect: CGRect,
        customers customersRect: CGRect,
        customerRows: [String]? = nil
    ) throws -> ERDiagramEdgeRenderer.Route {
        try #require(ERDiagramEdgeRenderer.routes(
            edges: [edge],
            nodeRects: [orders: ordersRect, customers: customersRect],
            nodeIndex: nodeIndex,
            columnsByNode: [orders: orderColumns, customers: customerRows ?? customerColumns]
        ).first)
    }

    // Every subpath's first and last point, in drawing order: the trunk, then one stub per row.
    private func subpaths(of path: CGPath) -> [(start: CGPoint, end: CGPoint)] {
        var result: [(start: CGPoint, end: CGPoint)] = []
        path.applyWithBlock { element in
            let points = element.pointee.points
            switch element.pointee.type {
            case .moveToPoint:
                result.append((points[0], points[0]))
            case .addLineToPoint:
                result[result.count - 1].end = points[0]
            case .addQuadCurveToPoint:
                result[result.count - 1].end = points[1]
            case .addCurveToPoint:
                result[result.count - 1].end = points[2]
            default:
                break
            }
        }
        return result
    }

    // The trunk's bend: its start, both controls and its end.
    private func trunkCurve(of path: CGPath) -> [CGPoint] {
        var curve: [CGPoint] = []
        var current = CGPoint.zero
        path.applyWithBlock { element in
            let points = element.pointee.points
            switch element.pointee.type {
            case .moveToPoint:
                current = points[0]
            case .addLineToPoint:
                current = points[0]
            case .addCurveToPoint:
                if curve.isEmpty {
                    curve = [current, points[0], points[1], points[2]]
                }
                current = points[2]
            default:
                break
            }
        }
        return curve
    }

    // Points along every segment the path draws.
    private func samples(of path: CGPath) -> [CGPoint] {
        var points: [CGPoint] = []
        var current = CGPoint.zero
        path.applyWithBlock { element in
            let p = element.pointee.points
            switch element.pointee.type {
            case .moveToPoint:
                current = p[0]
            case .addLineToPoint:
                for step in 0...20 {
                    let t = CGFloat(step) / 20
                    points.append(CGPoint(x: current.x + (p[0].x - current.x) * t, y: current.y + (p[0].y - current.y) * t))
                }
                current = p[0]
            case .addCurveToPoint:
                for step in 0...60 {
                    let t = CGFloat(step) / 60
                    let u = 1 - t
                    points.append(CGPoint(
                        x: u * u * u * current.x + 3 * u * u * t * p[0].x + 3 * u * t * t * p[1].x + t * t * t * p[2].x,
                        y: u * u * u * current.y + 3 * u * u * t * p[0].y + 3 * u * t * t * p[1].y + t * t * t * p[2].y
                    ))
                }
                current = p[2]
            default:
                break
            }
        }
        return points
    }

    private func rowMidY(_ index: Int, in rect: CGRect) -> CGFloat {
        ERDiagramLayout.rowRect(at: index, in: rect).midY
    }

    @Test("Tables standing apart join the key's row to the referenced row, on the sides that face")
    func facingTablesJoinTheirRows() throws {
        let left = rect(x: 0, y: 0)
        let right = rect(x: 500, y: 120)

        let trunk = try #require(subpaths(of: route(edge([("customer_id", "id")]), orders: left, customers: right).path).first)

        #expect(trunk.start == CGPoint(x: left.maxX, y: rowMidY(1, in: left)))
        #expect(trunk.end == CGPoint(x: right.minX, y: rowMidY(0, in: right)))
    }

    @Test("Two keys between the same tables leave from their own rows")
    func twoKeysLeaveFromTheirOwnRows() throws {
        let left = rect(x: 0, y: 0)
        let right = rect(x: 500, y: 0)

        let first = try #require(subpaths(of: route(edge([("customer_id", "id")]), orders: left, customers: right).path).first)
        let second = try #require(subpaths(
            of: route(edge([("billing_customer_id", "id")], name: "fk_orders_billing"), orders: left, customers: right).path
        ).first)

        #expect(first.start.y == rowMidY(1, in: left))
        #expect(second.start.y == rowMidY(2, in: left))
        #expect(first.end == second.end)
    }

    @Test("A table to the right of the one it references leaves from its left side")
    func reversedTablesSwapSides() throws {
        let trunk = try #require(subpaths(
            of: route(edge([("customer_id", "id")]), orders: rect(x: 500, y: 0), customers: rect(x: 0, y: 0)).path
        ).first)

        #expect(trunk.start.x == 500)
        #expect(trunk.end.x == ERDiagramLayout.nodeWidth)
    }

    @Test("Stacked tables join on one side, and the line loops out past them")
    func stackedTablesLoopOnOneSide() throws {
        let top = rect(x: 100, y: 0)
        let bottom = rect(x: 100, y: 300)

        let route = try route(edge([("customer_id", "id")]), orders: top, customers: bottom)
        let trunk = try #require(subpaths(of: route.path).first)

        #expect(trunk.start == CGPoint(x: top.maxX, y: rowMidY(1, in: top)))
        #expect(trunk.end == CGPoint(x: bottom.maxX, y: rowMidY(0, in: bottom)))
        #expect(route.path.boundingBoxOfPath.maxX > top.maxX + 20)
        #expect(route.path.boundingBoxOfPath.minX >= top.maxX)
    }

    @Test("A composite key fans its rows into one junction on each table, so it stays one line")
    func compositeKeyFansIntoOneTrunk() throws {
        let left = rect(x: 0, y: 0)
        let right = rect(x: 500, y: 0)
        let composite = edge([("customer_id", "email"), ("billing_customer_id", "id")])

        let parts = try subpaths(of: route(composite, orders: left, customers: right).path)
        let trunk = try #require(parts.first)
        let stubs = parts.dropFirst()
        let offset = ERDiagramEdgeRenderer.junctionOffset

        #expect(trunk.start == CGPoint(x: left.maxX + offset, y: (rowMidY(1, in: left) + rowMidY(2, in: left)) / 2))
        #expect(trunk.end == CGPoint(x: right.minX - offset, y: (rowMidY(0, in: right) + rowMidY(1, in: right)) / 2))
        let starts = stubs.map { $0.start }
        let ends = stubs.map { $0.end }
        #expect(starts == [
            CGPoint(x: left.maxX, y: rowMidY(1, in: left)),
            CGPoint(x: left.maxX, y: rowMidY(2, in: left)),
            CGPoint(x: right.minX, y: rowMidY(0, in: right)),
            CGPoint(x: right.minX, y: rowMidY(1, in: right)),
        ])
        #expect(ends == [trunk.start, trunk.start, trunk.end, trunk.end])
    }

    @Test("A row the table does not draw, as in compact mode, meets the table at its name")
    func hiddenRowMeetsTheHeader() throws {
        let left = rect(x: 0, y: 0)
        let right = rect(x: 500, y: 0)

        let trunk = try #require(subpaths(
            of: route(edge([("customer_id", "email")]), orders: left, customers: right, customerRows: ["id"]).path
        ).first)

        #expect(trunk.end == CGPoint(x: right.minX, y: right.minY + ERDiagramLayout.headerHeight / 2))
    }

    @Test("A key referencing its own table loops from its row to the referenced row")
    func selfKeyLoopsBetweenItsRows() throws {
        let table = rect(x: 0, y: 0)
        let selfKey = EREdge(
            id: UUID(),
            fkName: "fk_parent",
            fromTable: "orders",
            toTable: "orders",
            columns: [ERColumnPair(from: "status", to: "id")],
            cardinality: .zeroOrManyToOne
        )

        let route = try #require(ERDiagramEdgeRenderer.routes(
            edges: [selfKey], nodeRects: [orders: table], nodeIndex: nodeIndex, columnsByNode: [orders: orderColumns]
        ).first)
        let trunk = try #require(subpaths(of: route.path).first)

        #expect(trunk.start == CGPoint(x: table.maxX, y: rowMidY(3, in: table)))
        #expect(trunk.end == CGPoint(x: table.maxX, y: rowMidY(0, in: table)))
        #expect(route.path.boundingBoxOfPath.maxX - table.maxX < ERDiagramLayout.horizontalGap)
    }

    @Test("A composite key into its own table whose two fans meet at one point still shows its rows")
    func selfCompositeWithOneJunctionKeepsItsStubs() throws {
        let rows = ["a", "b", "c", "d", "e"]
        let table = CGRect(x: 0, y: 0, width: ERDiagramLayout.nodeWidth, height: ERDiagramLayout.estimateHeight(columnCount: 5))
        let key = EREdge(
            id: UUID(),
            fkName: "fk_pair",
            fromTable: "orders",
            toTable: "orders",
            columns: [ERColumnPair(from: "a", to: "b"), ERColumnPair(from: "e", to: "d")],
            cardinality: .manyToOne
        )

        let route = try #require(ERDiagramEdgeRenderer.routes(
            edges: [key], nodeRects: [orders: table], nodeIndex: nodeIndex, columnsByNode: [orders: rows]
        ).first)
        let parts = subpaths(of: route.path)

        #expect(parts.count == 5)
        #expect(abs(parts[0].start.y - parts[0].end.y) >= 28)
    }

    @Test("A key dropped and added again under its name takes a line of its own", arguments: [false, true])
    func replacedKeyTakesItsOwnLine(connectsColumns: Bool) {
        let left = rect(x: 0, y: 0)
        let right = rect(x: 500, y: 0)
        let dropped = { () -> EREdge in
            var edge = edge([("customer_id", "id")])
            edge.stagedEdit = .dropped
            return edge
        }()
        let added = { () -> EREdge in
            var edge = edge([("customer_id", "id")])
            edge.stagedEdit = .added
            return edge
        }()

        let routes = ERDiagramEdgeRenderer.routes(
            edges: [dropped, added],
            nodeRects: [orders: left, customers: right],
            nodeIndex: nodeIndex,
            columnsByNode: connectsColumns ? [orders: orderColumns, customers: customerColumns] : nil
        )

        #expect(routes.count == 2)
        #expect(routes[0].path.currentPoint != routes[1].path.currentPoint)
        let hit = ERDiagramEdgeRenderer.edgeId(at: routes[0].path.currentPoint, tolerance: 1, in: routes)
        #expect(hit == dropped.id)
    }

    @Test("Tables side by side always join on the sides that face, a fan giving way to the markers in a narrow gap")
    func sideBySideTablesAlwaysFace() throws {
        let left = rect(x: 0, y: 0)
        let single = edge([("customer_id", "id")])
        let composite = edge([("customer_id", "email"), ("billing_customer_id", "id")])
        func route(_ edge: EREdge, gap: CGFloat) throws -> ERDiagramEdgeRenderer.Route {
            try self.route(edge, orders: left, customers: rect(x: left.maxX + gap, y: 0))
        }
        func trunk(_ edge: EREdge, gap: CGFloat) throws -> (start: CGPoint, end: CGPoint) {
            try #require(subpaths(of: route(edge, gap: gap).path).first)
        }

        let narrow = try trunk(single, gap: 30)
        #expect(narrow.start.x == left.maxX)
        #expect(narrow.end.x == left.maxX + 30)

        let roomy = try trunk(composite, gap: 80)
        #expect(roomy.start.x == left.maxX + ERDiagramEdgeRenderer.junctionOffset)
        #expect(roomy.end.x == left.maxX + 80 - ERDiagramEdgeRenderer.junctionOffset)

        let squeezed = try trunk(composite, gap: 60)
        #expect(squeezed.start.x == left.maxX + 12)
        #expect(squeezed.end.x == left.maxX + 60 - 12)

        let tight = try route(composite, gap: 30)
        #expect(tight.path.boundingBoxOfPath.minX >= left.maxX)
        #expect(tight.path.boundingBoxOfPath.maxX <= left.maxX + 30)
    }

    @Test("A table below and to the right of the one it references still loops on the trailing side")
    func stackedLoopStaysOnTheTrailingSide() throws {
        let referenced = rect(x: 100, y: 0)
        let child = rect(x: 160, y: 300)

        let route = try route(edge([("customer_id", "id")]), orders: child, customers: referenced)

        #expect(route.path.boundingBoxOfPath.minX >= referenced.maxX)
        #expect(route.bounds.minX > 0)
    }

    @Test("Stacked tables with different right edges are joined by a line that passes through neither")
    func stackedLoopClearsBothTables() throws {
        let source = rect(x: 0, y: 0)
        let tallRows = (0..<40).map { "c\($0)" }
        let target = CGRect(
            x: 180, y: 120, width: ERDiagramLayout.nodeWidth, height: ERDiagramLayout.estimateHeight(columnCount: 40)
        )
        let key = EREdge(
            id: UUID(), fkName: "fk_deep", fromTable: "orders", toTable: "customers",
            columns: [ERColumnPair(from: "customer_id", to: "c31")], cardinality: .manyToOne
        )

        let route = try #require(ERDiagramEdgeRenderer.routes(
            edges: [key],
            nodeRects: [orders: source, customers: target],
            nodeIndex: nodeIndex,
            columnsByNode: [orders: orderColumns, customers: tallRows]
        ).first)

        let inside = samples(of: route.path).filter {
            source.insetBy(dx: 0.5, dy: 0.5).contains($0) || target.insetBy(dx: 0.5, dy: 0.5).contains($0)
        }
        #expect(inside.isEmpty)
    }

    @Test("A composite key into its own table bends out past both fans, so its markers stay on the line")
    func selfCompositeBendsPastItsFans() throws {
        let rows = ["a", "b", "c", "d", "e"]
        let table = CGRect(x: 0, y: 0, width: ERDiagramLayout.nodeWidth, height: ERDiagramLayout.estimateHeight(columnCount: 5))
        let key = EREdge(
            id: UUID(), fkName: "fk_pair", fromTable: "orders", toTable: "orders",
            columns: [ERColumnPair(from: "a", to: "b"), ERColumnPair(from: "e", to: "d")], cardinality: .manyToOne
        )

        let route = try #require(ERDiagramEdgeRenderer.routes(
            edges: [key], nodeRects: [orders: table], nodeIndex: nodeIndex, columnsByNode: [orders: rows]
        ).first)
        let curve = trunkCurve(of: route.path)

        try #require(curve.count == 4)
        #expect(curve[1].x > curve[0].x)
        #expect(curve[2].x > curve[3].x)
        #expect(route.bounds.maxX - table.maxX < 80)
    }

    @Test("A composite key whose rows are apart meets past the markers of the rows between them")
    func splitCompositeJunctionClearsTheRowsBetween() throws {
        let left = rect(x: 0, y: 0)
        let right = rect(x: 500, y: 0)

        let trunk = try #require(subpaths(
            of: route(edge([("id", "id"), ("status", "tenant_id")]), orders: left, customers: right).path
        ).first)

        #expect(trunk.start.x - left.maxX > ERDiagramEdgeRenderer.junctionOffset + 20)
    }

    @Test("A composite key with one row compact mode hides meets the table at its name")
    func partlyHiddenCompositeMeetsTheHeader() throws {
        let left = rect(x: 0, y: 0)
        let right = rect(x: 500, y: 0)

        let parts = try subpaths(
            of: route(
                edge([("customer_id", "id"), ("billing_customer_id", "email")]),
                orders: left, customers: right, customerRows: ["id"]
            ).path
        )

        #expect(parts.first?.end == CGPoint(x: right.minX, y: right.minY + ERDiagramLayout.headerHeight / 2))
        #expect(parts.count == 3)
    }

    @Test("A key on the row next to the one it references spreads its ports far enough for both markers")
    func adjacentSelfKeyKeepsItsMarkersApart() throws {
        let table = rect(x: 0, y: 0)
        let parent = EREdge(
            id: UUID(),
            fkName: "fk_parent",
            fromTable: "orders",
            toTable: "orders",
            columns: [ERColumnPair(from: "customer_id", to: "id")],
            cardinality: .zeroOrManyToOne
        )

        let route = try #require(ERDiagramEdgeRenderer.routes(
            edges: [parent], nodeRects: [orders: table], nodeIndex: nodeIndex, columnsByNode: [orders: orderColumns]
        ).first)
        let trunk = try #require(subpaths(of: route.path).first)

        #expect(abs(trunk.start.y - trunk.end.y) >= 28)
        #expect(trunk.start.y > trunk.end.y)
        #expect(ERDiagramLayout.rowRect(at: 1, in: table).contains(CGPoint(x: 1, y: trunk.start.y)))
        #expect(ERDiagramLayout.rowRect(at: 0, in: table).contains(CGPoint(x: 1, y: trunk.end.y)))
    }

    @Test("The export crop reaches a line that loops out past the tables")
    func drawnBoundsCoverTheLoop() {
        let top = ERTableNode(
            id: orders, tableName: "orders",
            columns: [], displayColumns: orderColumns.map(display), clusterId: nil
        )
        let bottom = ERTableNode(
            id: customers, tableName: "customers",
            columns: [], displayColumns: customerColumns.map(display), clusterId: nil
        )
        let topRect = rect(x: 100, y: 0)
        let bottomRect = rect(x: 100, y: 300)
        let scene = ERDiagramScene(
            nodes: [top, bottom],
            edges: [edge([("customer_id", "id")])],
            nodeRects: [orders: topRect, customers: bottomRect],
            nodeIndex: nodeIndex
        )

        let bounds = ERDiagramSceneRenderer.drawnBounds(of: scene)

        #expect(bounds.maxX > topRect.maxX + 20)
        #expect(bounds.contains(topRect.union(bottomRect)))
    }

    @Test("Tooltip regions cover the whole drawn line, stubs included")
    func toolTipRectsCoverTheLine() throws {
        let route = try route(
            edge([("customer_id", "tenant_id"), ("billing_customer_id", "id")]),
            orders: rect(x: 0, y: 0),
            customers: rect(x: 500, y: 200)
        )
        let rects = ERDiagramEdgeRenderer.toolTipRects(for: route, padding: 4)
        let curve = trunkCurve(of: route.path)
        try #require(curve.count == 4)
        let onTrunk = (0...40).map { step -> CGPoint in
            let t = CGFloat(step) / 40
            let u = 1 - t
            return CGPoint(
                x: u * u * u * curve[0].x + 3 * u * u * t * curve[1].x + 3 * u * t * t * curve[2].x + t * t * t * curve[3].x,
                y: u * u * u * curve[0].y + 3 * u * u * t * curve[1].y + 3 * u * t * t * curve[2].y + t * t * t * curve[3].y
            )
        }
        let stubs = subpaths(of: route.path).dropFirst().flatMap { [$0.start, $0.end] }

        #expect(rects.allSatisfy { route.path.boundingBoxOfPath.insetBy(dx: -5, dy: -5).contains($0) })
        #expect((onTrunk + stubs).allSatisfy { point in rects.contains { $0.insetBy(dx: -1, dy: -1).contains(point) } })
    }

    @Test("A hovered and a selected relationship tint the rows they join on both tables, selection first")
    func relationshipRowsFollowHoverAndSelection() {
        let hovered = edge([("customer_id", "id")])
        let selected = edge([("billing_customer_id", "id")], name: "fk_orders_billing")
        let scene = ERDiagramScene(edges: [hovered, selected], selectedEdgeId: selected.id)

        let rows = ERDiagramSceneRenderer.relationshipRows(of: scene, hoveredEdgeId: hovered.id)

        #expect(rows["orders"] == [CatalogName("customer_id"): .hovered, CatalogName("billing_customer_id"): .selected])
        #expect(rows["customers"] == [CatalogName("id"): .selected])
        #expect(ERDiagramSceneRenderer.relationshipRows(of: ERDiagramScene(edges: [hovered]), hoveredEdgeId: nil).isEmpty)
    }

    private func display(_ name: String) -> ERColumnDisplay {
        ERColumnDisplay(id: name, name: name, dataType: "integer", isPrimaryKey: name == "id", isForeignKey: false, isNullable: true)
    }
}

@MainActor
struct ERDiagramRelationshipDescriptionTests {
    private func edge(_ pairs: [(String, String)], cardinality: ERCardinality = .manyToOne, staged: ERStagedEdit? = nil) -> EREdge {
        EREdge(
            id: UUID(),
            fkName: cardinality == .manyToMany ? "order_tags" : "fk_order_items_product",
            fromTable: "order_items",
            toTable: "order_products",
            columns: pairs.map { ERColumnPair(from: $0.0, to: $0.1) },
            cardinality: cardinality,
            stagedEdit: staged
        )
    }

    @Test("The tooltip names the key, then one column pair per line")
    func namesTheKeyAndEachPair() {
        #expect(ERDiagramRelationshipDescription.toolTip(for: edge([("order_id", "order_id"), ("product_id", "product_id")])) == """
        fk_order_items_product
        order_items.order_id → order_products.order_id
        order_items.product_id → order_products.product_id
        """)
    }

    @Test("A collapsed junction names the table it stands for")
    func collapsedJunctionNamesItsTable() {
        #expect(ERDiagramRelationshipDescription.toolTip(for: edge([], cardinality: .manyToMany)) == "Many-to-many through order_tags")
    }

    @Test("A staged key says it is not saved yet")
    func stagedKeySaysSo() {
        let tip = ERDiagramRelationshipDescription.toolTip(for: edge([("order_id", "id")], staged: .added))
        #expect(tip.hasSuffix("\nAdded, not saved yet"))
    }
}
