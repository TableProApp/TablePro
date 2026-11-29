import AppKit

@MainActor
enum ERDiagramEdgeRenderer {
    private struct ResolvedEdge {
        let edge: EREdge
        let fromId: UUID
        let toId: UUID
        let fromRect: CGRect
        let toRect: CGRect
    }

    private static let strokeWidth: CGFloat = 1.5
    private static let hoveredStrokeWidth: CGFloat = 2.25
    nonisolated private static let selectedStrokeWidth: CGFloat = 3
    private static let dashPattern: [CGFloat] = [6, 4]

    struct Route {
        let edge: EREdge
        let path: CGPath
        let markers: [CGPath]

        // Padded by the widest stroke, whose round caps reach half of it past the path.
        var bounds: CGRect {
            markers.reduce(path.boundingBoxOfPath) { $0.union($1.boundingBoxOfPath) }
                .insetBy(dx: -selectedStrokeWidth, dy: -selectedStrokeWidth)
        }

        func reaches(_ rect: CGRect) -> Bool {
            bounds.intersects(rect)
        }
    }

    struct Colors {
        let stroke: CGColor
        let selection: CGColor
        let dropped: CGColor
    }

    // Every route is computed, since a node's ports are shared out among all its edges; only the
    // strokes are limited to the edges that cross the rect being drawn. The hovered and the selected
    // edge go last, so no other line crosses over them.
    static func drawRoutes(
        _ routes: [Route],
        colors: Colors,
        selectedEdgeId: UUID?,
        hoveredEdgeId: UUID? = nil,
        dirtyRect: CGRect,
        on canvas: some ERDiagramCanvas
    ) {
        for route in drawingOrder(routes, selectedEdgeId: selectedEdgeId, hoveredEdgeId: hoveredEdgeId)
            where route.reaches(dirtyRect) {
            let color: CGColor
            let lineWidth: CGFloat
            if route.edge.id == selectedEdgeId {
                color = colors.selection
                lineWidth = selectedStrokeWidth
            } else if route.edge.id == hoveredEdgeId {
                color = colors.selection
                lineWidth = hoveredStrokeWidth
            } else {
                color = route.edge.stagedEdit == .dropped ? colors.dropped : colors.stroke
                lineWidth = strokeWidth
            }
            let isPending = route.edge.stagedEdit != nil
            // Each part is its own stroke, so a translucent edge darkens where a marker crosses it.
            for part in [route.path] + route.markers {
                let drawn = isPending ? part.copy(dashingWithPhase: 0, lengths: dashPattern) : part
                canvas.stroke(drawn, color: color, lineWidth: lineWidth, rounded: true)
            }
        }
    }

    private static func drawingOrder(_ routes: [Route], selectedEdgeId: UUID?, hoveredEdgeId: UUID?) -> [Route] {
        guard selectedEdgeId != nil || hoveredEdgeId != nil else { return routes }
        return routes.filter { $0.edge.id != selectedEdgeId && $0.edge.id != hoveredEdgeId }
            + routes.filter { $0.edge.id == hoveredEdgeId && $0.edge.id != selectedEdgeId }
            + routes.filter { $0.edge.id == selectedEdgeId }
    }

    // The topmost edge within `tolerance` of the point, in the order the edges are drawn.
    static func edgeId(
        at point: CGPoint,
        tolerance: CGFloat,
        in routes: [Route],
        selectedEdgeId: UUID? = nil,
        hoveredEdgeId: UUID? = nil
    ) -> UUID? {
        drawingOrder(routes, selectedEdgeId: selectedEdgeId, hoveredEdgeId: hoveredEdgeId)
            .reversed()
            .first { route in
                route.path.boundingBoxOfPath.insetBy(dx: -tolerance, dy: -tolerance).contains(point)
                    && route.path
                    .copy(strokingWithWidth: tolerance * 2, lineCap: .round, lineJoin: .round, miterLimit: 1)
                    .contains(point)
            }?
            .edge.id
    }

    // Thin boxes along the drawn path: a tooltip region is a rectangle, and one box per edge would
    // cover the tables and edges its bend encloses.
    static func toolTipRects(for route: Route, padding: CGFloat) -> [CGRect] {
        var rects: [CGRect] = []
        var current = CGPoint.zero
        func segment(to point: CGPoint) {
            rects.append(CGRect(
                x: min(current.x, point.x),
                y: min(current.y, point.y),
                width: abs(point.x - current.x),
                height: abs(point.y - current.y)
            ).insetBy(dx: -padding, dy: -padding))
            current = point
        }
        route.path.applyWithBlock { element in
            let points = element.pointee.points
            switch element.pointee.type {
            case .moveToPoint:
                current = points[0]
            case .addLineToPoint:
                segment(to: points[0])
            case .addQuadCurveToPoint:
                let start = current
                for step in 1...toolTipSamples {
                    let t = CGFloat(step) / CGFloat(toolTipSamples)
                    let u = 1 - t
                    segment(to: CGPoint(
                        x: u * u * start.x + 2 * u * t * points[0].x + t * t * points[1].x,
                        y: u * u * start.y + 2 * u * t * points[0].y + t * t * points[1].y
                    ))
                }
            case .addCurveToPoint:
                let start = current
                for step in 1...toolTipSamples {
                    segment(to: cubicPoint(start, points[0], points[1], points[2], at: CGFloat(step) / CGFloat(toolTipSamples)))
                }
            case .closeSubpath:
                break
            @unknown default:
                break
            }
        }
        return rects
    }

    private static let toolTipSamples = 6

    private static func cubicPoint(_ p0: CGPoint, _ p1: CGPoint, _ p2: CGPoint, _ p3: CGPoint, at t: CGFloat) -> CGPoint {
        let u = 1 - t
        return CGPoint(
            x: u * u * u * p0.x + 3 * u * u * t * p1.x + 3 * u * t * t * p2.x + t * t * t * p3.x,
            y: u * u * u * p0.y + 3 * u * u * t * p1.y + 3 * u * t * t * p2.y + t * t * t * p3.y
        )
    }

    static func routes(for scene: ERDiagramScene) -> [Route] {
        routes(
            edges: scene.edges,
            nodeRects: scene.nodeRects,
            nodeIndex: scene.nodeIndex,
            columnsByNode: scene.connectsColumns
                ? Dictionary(scene.nodes.map { ($0.id, $0.displayColumns.map(\.name)) }, uniquingKeysWith: { first, _ in first })
                : nil
        )
    }

    // `columnsByNode` holds each table's drawn rows; without it every edge meets its tables' borders.
    static func routes(
        edges: [EREdge],
        nodeRects: [UUID: CGRect],
        nodeIndex: [CatalogName: UUID],
        columnsByNode: [UUID: [String]]? = nil
    ) -> [Route] {
        let resolved: [ResolvedEdge] = edges.compactMap { edge -> ResolvedEdge? in
            guard let fromId = nodeIndex[CatalogName(edge.fromTable)],
                  let toId = nodeIndex[CatalogName(edge.toTable)],
                  let fromRect = nodeRects[fromId],
                  let toRect = nodeRects[toId]
            else { return nil }
            return ResolvedEdge(edge: edge, fromId: fromId, toId: toId, fromRect: fromRect, toRect: toRect)
        }
        var selfLoopIndex: [UUID: Int] = [:]
        var selfLoopCounts: [UUID: Int] = [:]
        for item in resolved where item.fromId == item.toId {
            selfLoopIndex[item.edge.id] = selfLoopCounts[item.fromId, default: 0]
            selfLoopCounts[item.fromId, default: 0] += 1
        }
        guard let columnsByNode else {
            return tableRoutes(resolved, selfLoopIndex: selfLoopIndex)
        }
        // Two keys on the same rows, or a key dropped and added again, would draw on one path.
        struct SharedEnds: Hashable {
            let from: UUID
            let to: UUID
            let fromRows: [Int]
            let toRows: [Int]
        }
        var parallelIndex: [UUID: Int] = [:]
        var parallelCounts: [SharedEnds: Int] = [:]
        for item in resolved where item.fromId != item.toId {
            let key = SharedEnds(
                from: item.fromId,
                to: item.toId,
                fromRows: rowIndices(of: item.edge.fromColumns, in: columnsByNode[item.fromId]) ?? [],
                toRows: rowIndices(of: item.edge.toColumns, in: columnsByNode[item.toId]) ?? []
            )
            parallelIndex[item.edge.id] = parallelCounts[key, default: 0]
            parallelCounts[key, default: 0] += 1
        }
        return resolved.map { item in
            columnRoute(
                item,
                columnsByNode: columnsByNode,
                loopIndex: selfLoopIndex[item.edge.id] ?? 0,
                parallelIndex: parallelIndex[item.edge.id] ?? 0
            )
        }
    }

    // MARK: - Table Anchors

    private static func tableRoutes(_ resolved: [ResolvedEdge], selfLoopIndex: [UUID: Int]) -> [Route] {
        // A self edge never takes a border port, so it stays out of the port counts.
        let pairs = resolved.filter { $0.fromId != $0.toId }
        var srcCounts: [UUID: Int] = [:]
        var dstCounts: [UUID: Int] = [:]
        for item in pairs {
            srcCounts[item.fromId, default: 0] += 1
            dstCounts[item.toId, default: 0] += 1
        }

        // Ports ordered by the far end's X keep a node's edges from crossing each other.
        var edgesBySource: [UUID: [ResolvedEdge]] = [:]
        var edgesByDest: [UUID: [ResolvedEdge]] = [:]
        for item in pairs {
            edgesBySource[item.fromId, default: []].append(item)
            edgesByDest[item.toId, default: []].append(item)
        }
        // Keyed by edge id: a key dropped and added again under its name is two edges of one name.
        var srcPortIndex: [UUID: Int] = [:]
        var dstPortIndex: [UUID: Int] = [:]
        for group in edgesBySource.values {
            for (idx, item) in group.sorted(by: { $0.toRect.midX < $1.toRect.midX }).enumerated() {
                srcPortIndex[item.edge.id] = idx
            }
        }
        for group in edgesByDest.values {
            for (idx, item) in group.sorted(by: { $0.fromRect.midX < $1.fromRect.midX }).enumerated() {
                dstPortIndex[item.edge.id] = idx
            }
        }

        return resolved.map { item in
            let id = item.edge.id
            if item.fromId == item.toId {
                return route(item.edge, loop: selfLoop(in: item.fromRect, index: selfLoopIndex[id] ?? 0))
            }
            let (source, destination, verticalPorts) = computePorts(
                from: item.fromRect, to: item.toRect,
                srcIdx: srcPortIndex[id] ?? 0, srcTotal: srcCounts[item.fromId] ?? 1,
                dstIdx: dstPortIndex[id] ?? 0, dstTotal: dstCounts[item.toId] ?? 1
            )
            let (curve, control1, control2) = bezierPath(from: source, to: destination, verticalPorts: verticalPorts)
            return Route(
                edge: item.edge,
                path: curve,
                markers: markers(for: item.edge, source: source, toward: control1, destination: destination, toward: control2)
            )
        }
    }

    private static func route(_ edge: EREdge, loop: SelfLoop) -> Route {
        Route(
            edge: edge,
            path: loop.path,
            markers: markers(
                for: edge,
                source: loop.source, toward: loop.sourceControl,
                destination: loop.destination, toward: loop.destinationControl
            )
        )
    }

    private static func markers(
        for edge: EREdge,
        source: CGPoint, toward sourceTarget: CGPoint,
        destination: CGPoint, toward destinationTarget: CGPoint
    ) -> [CGPath] {
        sourceMarker(cardinality: edge.cardinality, at: source, toward: sourceTarget)
            + destinationMarker(cardinality: edge.cardinality, at: destination, toward: destinationTarget)
    }

    private static func withStubs(_ path: CGPath, _ stubs: [(CGPoint, CGPoint)]) -> CGPath {
        guard !stubs.isEmpty else { return path }
        let combined = CGMutablePath()
        combined.addPath(path)
        for (start, end) in stubs {
            combined.move(to: start)
            combined.addLine(to: end)
        }
        return combined
    }

    // MARK: - Column Anchors

    private enum Side {
        case left
        case right

        var outward: CGFloat { self == .right ? 1 : -1 }

        func border(of rect: CGRect) -> CGFloat {
            self == .right ? rect.maxX : rect.minX
        }
    }

    // Where a trunk leaves a table: on the row it names, or for a composite key at a junction its
    // rows fan into, so every column the key holds stays visibly connected and the key stays one line.
    private struct Anchor {
        let port: CGPoint
        let stubs: [(CGPoint, CGPoint)]

        func moved(toY y: CGFloat) -> Anchor {
            let moved = CGPoint(x: port.x, y: y)
            return Anchor(port: moved, stubs: stubs.map { ($0.0, moved) })
        }
    }

    // A composite key's rows meet this far off the border, before the cardinality marker. In points,
    // as the markers are, and with the marker inside the 80 pt of padding the canvas keeps.
    static let junctionOffset: CGFloat = 16

    // Past the markers of a row lying between a composite key's own rows.
    private static let markerClearance: CGFloat = 30

    // A bar reaches 10 pt across its line and a crow's foot 8, plus their strokes.
    private static let minimumMarkerSpacing: CGFloat = 28

    // How far a compound marker runs along its line: the inner bar or circle sits 14 pt in.
    private static let markerLength: CGFloat = 14

    // The shortest trunk left between two ends' markers on facing sides.
    private static let minimumTrunk: CGFloat = 8

    // Nil when a row is not drawn: compact mode hides it, or the edge is a collapsed junction's.
    private static func rowIndices(of columns: [String], in rows: [String]?) -> [Int]? {
        guard let rows, !columns.isEmpty else { return nil }
        var indices: [Int] = []
        for column in columns {
            guard let index = rows.firstIndex(where: { CatalogName.same($0, column) }) else { return nil }
            if !indices.contains(index) {
                indices.append(index)
            }
        }
        return indices.sorted()
    }

    // A key with any row hidden meets the table at its name, so part of the key never reads as all of it.
    private static func anchor(
        columns: [String],
        rows: [String]?,
        rect: CGRect,
        side: Side,
        junctionLimit: CGFloat = .greatestFiniteMagnitude
    ) -> Anchor {
        let borderX = side.border(of: rect)
        guard let indices = rowIndices(of: columns, in: rows), let first = indices.first, let last = indices.last else {
            return Anchor(port: CGPoint(x: borderX, y: rect.minY + ERDiagramLayout.headerHeight / 2), stubs: [])
        }
        let ys = indices.map { ERDiagramLayout.rowRect(at: $0, in: rect).midY }
        guard ys.count > 1 else {
            return Anchor(port: CGPoint(x: borderX, y: ys[0]), stubs: [])
        }
        let isContiguous = last - first == indices.count - 1
        let offset = min(isContiguous ? junctionOffset : junctionOffset + markerClearance, junctionLimit)
        let junction = CGPoint(x: borderX + side.outward * offset, y: ys.reduce(0, +) / CGFloat(ys.count))
        return Anchor(port: junction, stubs: ys.map { (CGPoint(x: borderX, y: $0), junction) })
    }

    // Alternately below and above the shared line, within the row.
    private static func parallelShift(_ index: Int) -> CGFloat {
        guard index > 0 else { return 0 }
        let magnitude = min(CGFloat((index + 1) / 2) * 5 * ERDiagramLayout.typeScale, ERDiagramLayout.columnRowHeight / 2 - 1)
        return index.isMultiple(of: 2) ? -magnitude : magnitude
    }

    // Facing sides while the tables stand apart, however narrow the gap, since any other route would
    // cross one of them; stacked tables both use the trailing side and the line loops out past the
    // outer one (Schulze et al., JVLC 2014, section 4.1). The trailing side, as for a self loop,
    // because the canvas grows only to the right and down.
    private static func columnRoute(
        _ item: ResolvedEdge,
        columnsByNode: [UUID: [String]],
        loopIndex: Int,
        parallelIndex: Int
    ) -> Route {
        let edge = item.edge
        let fromRows = columnsByNode[item.fromId]
        let toRows = columnsByNode[item.toId]

        if item.fromId == item.toId {
            var source = anchor(columns: edge.fromColumns, rows: fromRows, rect: item.fromRect, side: .right)
            var destination = anchor(columns: edge.toColumns, rows: toRows, rect: item.toRect, side: .right)
            // One row, or the header, at both ends; two fans that meet at one point still show their rows.
            guard source.port != destination.port || !source.stubs.isEmpty || !destination.stubs.isEmpty else {
                return route(edge, loop: selfLoop(in: item.fromRect, index: loopIndex))
            }
            let gap = destination.port.y - source.port.y
            if abs(gap) < minimumMarkerSpacing {
                let middle = (source.port.y + destination.port.y) / 2
                let half = (gap < 0 ? -minimumMarkerSpacing : minimumMarkerSpacing) / 2
                source = source.moved(toY: middle - half)
                destination = destination.moved(toY: middle + half)
            }
            return trailingRoute(edge, source: source, destination: destination, outerX: item.fromRect.maxX, index: loopIndex)
        }

        let from = item.fromRect
        let to = item.toRect
        let shift = parallelShift(parallelIndex)
        let gap = max(to.minX - from.maxX, from.minX - to.maxX)
        guard gap > 0 else {
            let source = anchor(columns: edge.fromColumns, rows: fromRows, rect: from, side: .right)
            let destination = anchor(columns: edge.toColumns, rows: toRows, rect: to, side: .right)
            return trailingRoute(
                edge,
                source: source.moved(toY: source.port.y + shift),
                destination: destination.moved(toY: destination.port.y + shift),
                outerX: max(from.maxX, to.maxX),
                index: parallelIndex
            )
        }

        let fromSide: Side = from.midX < to.midX ? .right : .left
        let toSide: Side = fromSide == .right ? .left : .right
        // A narrow gap goes first to both markers and a short trunk; each fan gets what is left.
        let junctionLimit = max(0, (gap - 2 * markerLength - minimumTrunk) / 2)
        let facingSource = anchor(
            columns: edge.fromColumns, rows: fromRows, rect: from, side: fromSide, junctionLimit: junctionLimit
        )
        let facingDestination = anchor(
            columns: edge.toColumns, rows: toRows, rect: to, side: toSide, junctionLimit: junctionLimit
        )
        let source = facingSource.moved(toY: facingSource.port.y + shift)
        let destination = facingDestination.moved(toY: facingDestination.port.y + shift)
        // Never past the middle, or a short trunk would double back on itself.
        let distance = abs(destination.port.x - source.port.x)
        let offset = max(distance * 0.4, min(20, distance / 2))
        let control1 = CGPoint(x: source.port.x + fromSide.outward * offset, y: source.port.y)
        let control2 = CGPoint(x: destination.port.x + toSide.outward * offset, y: destination.port.y)
        let trunk = CGMutablePath()
        trunk.move(to: source.port)
        trunk.addCurve(to: destination.port, control1: control1, control2: control2)
        return Route(
            edge: edge,
            path: withStubs(trunk, source.stubs + destination.stubs),
            markers: markers(
                for: edge,
                source: source.port, toward: control1,
                destination: destination.port, toward: control2
            )
        )
    }

    // Each end first runs straight out to the farthest anchor, the outer table's border or a fan's
    // junction, on its own row, which lies beside its own table and so clear of the other; only there
    // does the line bend. Both controls stand `bow` past that point, so the bend stays outside both
    // tables and reaches three quarters of the way to them.
    private static func trailingRoute(
        _ edge: EREdge,
        source: Anchor,
        destination: Anchor,
        outerX: CGFloat,
        index: Int
    ) -> Route {
        let scale = ERDiagramLayout.typeScale
        let reachX = max(source.port.x, destination.port.x, outerX)
        let spread = abs(destination.port.y - source.port.y) / 2
        let preferred = min(max(40 * scale, spread * 1.6), ERDiagramLayout.horizontalGap) + CGFloat(index) * 16
        // The canvas keeps 80 pt of padding past the outermost table.
        let room = (outerX + loopReach - reachX) / 0.75
        let bow = max(minimumBow, min(preferred, maximumBow, room))
        let start = CGPoint(x: reachX, y: source.port.y)
        let end = CGPoint(x: reachX, y: destination.port.y)
        let path = CGMutablePath()
        path.move(to: source.port)
        if source.port.x < reachX {
            path.addLine(to: start)
        }
        path.addCurve(
            to: end,
            control1: CGPoint(x: reachX + bow, y: start.y),
            control2: CGPoint(x: reachX + bow, y: end.y)
        )
        if destination.port.x < reachX {
            path.addLine(to: destination.port)
        }
        return Route(
            edge: edge,
            path: withStubs(path, source.stubs + destination.stubs),
            markers: markers(
                for: edge,
                source: source.port, toward: CGPoint(x: source.port.x + 1, y: source.port.y),
                destination: destination.port, toward: CGPoint(x: destination.port.x + 1, y: destination.port.y)
            )
        )
    }

    private static let loopReach: CGFloat = 76
    private static let minimumBow: CGFloat = 16

    // MARK: - Self Loop

    struct SelfLoop {
        let source: CGPoint
        let destination: CGPoint
        let sourceControl: CGPoint
        let destinationControl: CGPoint

        var path: CGPath {
            let path = CGMutablePath()
            path.move(to: source)
            path.addCurve(to: destination, control1: sourceControl, control2: destinationControl)
            return path
        }
    }

    // Out of the trailing edge and back (TSE93 5.1.3); the reach `3 * bow * t * (1 - t)` never re-enters the node.
    static func selfLoop(in rect: CGRect, index: Int) -> SelfLoop {
        let scale = ERDiagramLayout.typeScale
        let spread = min(
            max(14 * scale, rect.height * 0.25) + CGFloat(index) * 8 * scale,
            max(8 * scale, rect.height / 2 - 8)
        )
        let bow = min(
            min(max(40 * scale, spread * 1.6), ERDiagramLayout.horizontalGap) + CGFloat(index) * 16,
            maximumBow
        )

        return SelfLoop(
            source: CGPoint(x: rect.maxX, y: rect.midY + spread),
            destination: CGPoint(x: rect.maxX, y: rect.midY - spread),
            sourceControl: CGPoint(x: rect.maxX + bow, y: rect.midY + spread),
            destinationControl: CGPoint(x: rect.maxX + bow, y: rect.midY - spread)
        )
    }

    // Keeps a nested loop inside the 80 pt of canvas padding the view model adds.
    private static let maximumBow: CGFloat = 84

    // MARK: - Cardinality Markers

    private static func sourceMarker(cardinality: ERCardinality, at point: CGPoint, toward target: CGPoint) -> [CGPath] {
        switch cardinality {
        case .oneToOne:
            return compoundEndMarker(at: point, toward: target, isMany: false, isMandatory: true)
        case .zeroOrOneToOne:
            return compoundEndMarker(at: point, toward: target, isMany: false, isMandatory: false)
        case .manyToOne:
            return compoundEndMarker(at: point, toward: target, isMany: true, isMandatory: true)
        case .zeroOrManyToOne:
            return compoundEndMarker(at: point, toward: target, isMany: true, isMandatory: false)
        case .manyToMany:
            return [crowFoot(at: point, toward: target)]
        }
    }

    private static func destinationMarker(cardinality: ERCardinality, at point: CGPoint, toward target: CGPoint) -> [CGPath] {
        switch cardinality {
        case .manyToMany:
            return [crowFoot(at: point, toward: target)]
        default:
            return [oneBar(at: point, toward: target)]
        }
    }

    private static func compoundEndMarker(
        at point: CGPoint,
        toward target: CGPoint,
        isMany: Bool,
        isMandatory: Bool
    ) -> [CGPath] {
        let outer = isMany ? crowFoot(at: point, toward: target) : oneBar(at: point, toward: target)

        let angle = atan2(target.y - point.y, target.x - point.x)
        let innerOffset: CGFloat = 14
        let innerPoint = CGPoint(x: point.x + innerOffset * cos(angle), y: point.y + innerOffset * sin(angle))
        let inner = isMandatory ? oneBar(at: innerPoint, toward: target) : circle(at: innerPoint)

        return [outer, inner]
    }

    private static func circle(at point: CGPoint) -> CGPath {
        let radius: CGFloat = 3.5
        let rect = CGRect(x: point.x - radius, y: point.y - radius, width: radius * 2, height: radius * 2)
        return CGPath(ellipseIn: rect, transform: nil)
    }

    // MARK: - Port Selection

    // Vertical ports only when the gap between the closest edges leaves room for a clean curve.
    static func computePorts(
        from fromRect: CGRect, to toRect: CGRect,
        srcIdx: Int, srcTotal: Int,
        dstIdx: Int, dstTotal: Int
    ) -> (CGPoint, CGPoint, Bool) {
        let fromCenter = CGPoint(x: fromRect.midX, y: fromRect.midY)
        let toCenter = CGPoint(x: toRect.midX, y: toRect.midY)

        let verticalGap: CGFloat
        if fromCenter.y < toCenter.y {
            verticalGap = toRect.minY - fromRect.maxY
        } else {
            verticalGap = fromRect.minY - toRect.maxY
        }

        let minGapForVertical: CGFloat = 30

        if verticalGap > minGapForVertical {
            let srcX = spreadOffset(in: fromRect.width, index: srcIdx, total: srcTotal, base: fromRect.minX)
            let dstX = spreadOffset(in: toRect.width, index: dstIdx, total: dstTotal, base: toRect.minX)
            if fromCenter.y < toCenter.y {
                return (CGPoint(x: srcX, y: fromRect.maxY), CGPoint(x: dstX, y: toRect.minY), true)
            } else {
                return (CGPoint(x: srcX, y: fromRect.minY), CGPoint(x: dstX, y: toRect.maxY), true)
            }
        } else {
            let srcY = spreadOffset(in: fromRect.height, index: srcIdx, total: srcTotal, base: fromRect.minY)
            let dstY = spreadOffset(in: toRect.height, index: dstIdx, total: dstTotal, base: toRect.minY)
            if fromCenter.x < toCenter.x {
                return (CGPoint(x: fromRect.maxX, y: srcY), CGPoint(x: toRect.minX, y: dstY), false)
            } else {
                return (CGPoint(x: fromRect.minX, y: srcY), CGPoint(x: toRect.maxX, y: dstY), false)
            }
        }
    }

    private static func spreadOffset(in length: CGFloat, index: Int, total: Int, base: CGFloat) -> CGFloat {
        let padding: CGFloat = min(length * 0.2, 30)
        let usable = length - padding * 2
        if total <= 1 { return base + length / 2 }
        let step = usable / CGFloat(total - 1)
        return base + padding + step * CGFloat(index)
    }

    // MARK: - Bezier Path

    static func bezierPath(from src: CGPoint, to dst: CGPoint, verticalPorts: Bool) -> (CGPath, CGPoint, CGPoint) {
        let cp1: CGPoint
        let cp2: CGPoint

        if verticalPorts {
            let offset = max(abs(dst.y - src.y) * 0.4, 20)
            cp1 = CGPoint(x: src.x, y: src.y + (dst.y > src.y ? offset : -offset))
            cp2 = CGPoint(x: dst.x, y: dst.y + (src.y > dst.y ? offset : -offset))
        } else {
            let offset = max(abs(dst.x - src.x) * 0.4, 20)
            cp1 = CGPoint(x: src.x + (dst.x > src.x ? offset : -offset), y: src.y)
            cp2 = CGPoint(x: dst.x + (src.x > dst.x ? offset : -offset), y: dst.y)
        }

        let path = CGMutablePath()
        path.move(to: src)
        path.addCurve(to: dst, control1: cp1, control2: cp2)
        return (path, cp1, cp2)
    }

    // MARK: - Crow's Foot (Many Side)

    private static func crowFoot(at point: CGPoint, toward target: CGPoint) -> CGPath {
        let length: CGFloat = 12
        let spread: CGFloat = 8
        let angle = atan2(target.y - point.y, target.x - point.x)

        let tip = CGPoint(x: point.x + length * cos(angle), y: point.y + length * sin(angle))
        let perpAngle = angle + .pi / 2

        let top = CGPoint(x: point.x + spread * cos(perpAngle), y: point.y + spread * sin(perpAngle))
        let bottom = CGPoint(x: point.x - spread * cos(perpAngle), y: point.y - spread * sin(perpAngle))

        let path = CGMutablePath()
        path.move(to: tip)
        path.addLine(to: top)
        path.move(to: tip)
        path.addLine(to: point)
        path.move(to: tip)
        path.addLine(to: bottom)
        return path
    }

    // MARK: - One Bar (PK Side)

    private static func oneBar(at point: CGPoint, toward target: CGPoint) -> CGPath {
        let barWidth: CGFloat = 10
        let angle = atan2(target.y - point.y, target.x - point.x)
        let perpAngle = angle + .pi / 2

        let top = CGPoint(x: point.x + barWidth * cos(perpAngle), y: point.y + barWidth * sin(perpAngle))
        let bottom = CGPoint(x: point.x - barWidth * cos(perpAngle), y: point.y - barWidth * sin(perpAngle))

        let path = CGMutablePath()
        path.move(to: top)
        path.addLine(to: bottom)
        return path
    }
}
