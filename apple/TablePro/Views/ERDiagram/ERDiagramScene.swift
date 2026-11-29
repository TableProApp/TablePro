import AppKit

struct ERDiagramScene {
    var nodes: [ERTableNode] = []
    var edges: [EREdge] = []
    var nodeRects: [UUID: CGRect] = [:]
    var nodeIndex: [CatalogName: UUID] = [:]
    var clusterColors: [UUID: NSColor] = [:]
    var selectedNodeIds: [UUID] = []
    var selectedEdgeId: UUID?
    var size = CGSize(width: 800, height: 600)
    // Relationship lines meet the rows of their columns; off, they meet the tables' borders.
    var connectsColumns = true

    var selectedNodeId: UUID? {
        get { selectedNodeIds.last }
        set { selectedNodeIds = newValue.map { [$0] } ?? [] }
    }
}

@MainActor
enum ERDiagramSceneRenderer {
    static let exportPadding: CGFloat = 40

    // A self loop, or a line between stacked tables, bends out past the tables it joins.
    static func drawnBounds(of scene: ERDiagramScene) -> CGRect {
        let tables = scene.nodeRects.values.reduce(CGRect.null) { $0.union($1) }
        return ERDiagramEdgeRenderer.routes(for: scene).reduce(tables) { $0.union($1.bounds) }
    }

    static func draw(
        _ scene: ERDiagramScene,
        palette: ERDiagramPalette,
        dirtyRect: CGRect,
        routes: [ERDiagramEdgeRenderer.Route]? = nil,
        hoveredEdgeId: UUID? = nil,
        on canvas: some ERDiagramCanvas
    ) {
        ERDiagramEdgeRenderer.drawRoutes(
            routes ?? ERDiagramEdgeRenderer.routes(for: scene),
            colors: ERDiagramEdgeRenderer.Colors(
                stroke: palette.edge,
                selection: palette.selectionRule,
                dropped: palette.droppedEdge
            ),
            selectedEdgeId: scene.selectedEdgeId,
            hoveredEdgeId: hoveredEdgeId,
            dirtyRect: dirtyRect,
            on: canvas
        )

        let relationshipRows = relationshipRows(of: scene, hoveredEdgeId: hoveredEdgeId)
        for node in scene.nodes {
            guard let rect = scene.nodeRects[node.id], rect.intersects(dirtyRect) else { continue }
            ERDiagramNodeRenderer.drawNode(
                node: node,
                rect: rect,
                isSelected: scene.selectedNodeIds.contains(node.id),
                clusterColor: scene.clusterColors[node.id],
                relationshipRows: relationshipRows[CatalogName(node.tableName)] ?? [:],
                palette: palette,
                on: canvas
            )
        }
    }

    // The columns the hovered and the selected relationship join, on both of its tables.
    static func relationshipRows(
        of scene: ERDiagramScene,
        hoveredEdgeId: UUID?
    ) -> [CatalogName: [CatalogName: ERRelationshipEmphasis]] {
        var rows: [CatalogName: [CatalogName: ERRelationshipEmphasis]] = [:]
        for (id, emphasis) in [(hoveredEdgeId, ERRelationshipEmphasis.hovered), (scene.selectedEdgeId, .selected)] {
            guard let id, let edge = scene.edges.first(where: { $0.id == id }) else { continue }
            for column in edge.fromColumns {
                rows[CatalogName(edge.fromTable), default: [:]][CatalogName(column)] = emphasis
            }
            for column in edge.toColumns {
                rows[CatalogName(edge.toTable), default: [:]][CatalogName(column)] = emphasis
            }
        }
        return rows
    }

    // MARK: - Exports

    private struct ExportFrame {
        let size: CGSize
        let origin: CGPoint
        let dirtyRect: CGRect
    }

    private static func exportFrame(of scene: ERDiagramScene) -> ExportFrame {
        let bounds = drawnBounds(of: scene)
        guard !bounds.isNull else {
            return ExportFrame(size: CGSize(width: 100, height: 100), origin: .zero, dirtyRect: .infinite)
        }
        return ExportFrame(
            size: CGSize(width: bounds.width + exportPadding * 2, height: bounds.height + exportPadding * 2),
            origin: CGPoint(x: exportPadding - bounds.minX, y: exportPadding - bounds.minY),
            dirtyRect: bounds
        )
    }

    private static func unselected(_ scene: ERDiagramScene) -> ERDiagramScene {
        var flat = scene
        flat.selectedNodeIds = []
        flat.selectedEdgeId = nil
        return flat
    }

    // An offscreen context has no appearance, so the canvas's is made current for the whole render.
    private static func renderExport(
        _ scene: ERDiagramScene,
        frame: ExportFrame,
        appearance: NSAppearance,
        into cgContext: CGContext
    ) {
        cgContext.translateBy(x: 0, y: frame.size.height)
        cgContext.scaleBy(x: 1, y: -1)

        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = NSGraphicsContext(cgContext: cgContext, flipped: true)

        let palette = ERDiagramPalette(appearance: appearance)
        let canvas = ERDiagramContextCanvas(context: cgContext)
        appearance.performAsCurrentDrawingAppearance {
            canvas.fill(CGPath(rect: CGRect(origin: .zero, size: frame.size), transform: nil), color: palette.backdrop)

            cgContext.saveGState()
            cgContext.translateBy(x: frame.origin.x, y: frame.origin.y)
            draw(unselected(scene), palette: palette, dirtyRect: frame.dirtyRect, on: canvas)
            cgContext.restoreGState()
        }
    }

    // A copy or a PNG renders on the main actor, so a bigger bitmap costs seconds and gigabytes; PDF and SVG keep full size.
    static let maxBitmapSide: CGFloat = 16_384
    static let maxBitmapPixels: CGFloat = 33_554_432

    static func bitmapScale(for size: CGSize, requested scale: CGFloat) -> CGFloat {
        guard size.width > 0, size.height > 0 else { return scale }
        let bySide = maxBitmapSide / max(size.width, size.height)
        let byArea = (maxBitmapPixels / (size.width * size.height)).squareRoot()
        return min(scale, bySide, byArea)
    }

    static func image(_ scene: ERDiagramScene, appearance: NSAppearance, scale: CGFloat) -> NSImage? {
        guard let rep = bitmap(scene, appearance: appearance, scale: scale) else { return nil }
        let image = NSImage(size: rep.size)
        image.addRepresentation(rep)
        return image
    }

    static func pngData(_ scene: ERDiagramScene, appearance: NSAppearance, scale: CGFloat) -> Data? {
        bitmap(scene, appearance: appearance, scale: scale)?.representation(using: .png, properties: [:])
    }

    private static func bitmap(_ scene: ERDiagramScene, appearance: NSAppearance, scale requested: CGFloat) -> NSBitmapImageRep? {
        let frame = exportFrame(of: scene)
        let scale = bitmapScale(for: frame.size, requested: requested)
        let pixelsWide = Int((frame.size.width * scale).rounded(.down))
        let pixelsHigh = Int((frame.size.height * scale).rounded(.down))
        guard pixelsWide > 0, pixelsHigh > 0 else { return nil }

        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: pixelsWide,
            pixelsHigh: pixelsHigh,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else { return nil }
        rep.size = frame.size

        guard let base = NSGraphicsContext(bitmapImageRep: rep) else { return nil }
        renderExport(scene, frame: frame, appearance: appearance, into: base.cgContext)
        return rep
    }

    static func pdfData(_ scene: ERDiagramScene, appearance: NSAppearance, title: String) -> Data? {
        let frame = exportFrame(of: scene)
        let data = NSMutableData()
        guard let consumer = CGDataConsumer(data: data as CFMutableData) else { return nil }
        var mediaBox = CGRect(origin: .zero, size: frame.size)
        let info: [CFString: Any] = [
            kCGPDFContextTitle: title,
            kCGPDFContextCreator: "TablePro",
        ]
        guard let context = CGContext(consumer: consumer, mediaBox: &mediaBox, info as CFDictionary) else { return nil }

        context.beginPDFPage(nil)
        context.saveGState()
        renderExport(scene, frame: frame, appearance: appearance, into: context)
        context.restoreGState()
        context.endPDFPage()
        context.closePDF()
        return data as Data
    }

    static func svgDocument(_ scene: ERDiagramScene, appearance: NSAppearance, title: String) -> String {
        let frame = exportFrame(of: scene)
        let palette = ERDiagramPalette(appearance: appearance)
        let canvas = ERDiagramSVGCanvas()
        appearance.performAsCurrentDrawingAppearance {
            canvas.fill(CGPath(rect: CGRect(origin: .zero, size: frame.size), transform: nil), color: palette.backdrop)
            canvas.translated(by: frame.origin) {
                draw(unselected(scene), palette: palette, dirtyRect: frame.dirtyRect, on: canvas)
            }
        }
        return canvas.document(size: frame.size, title: title)
    }
}
