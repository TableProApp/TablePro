import AppKit
import SwiftUI

struct ERDiagramView: View {
    @ObservedObject var viewModel: ERDiagramViewModel
    var onBuildJoinQuery: (([String]) -> Void)?
    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor

    private var viewport: DiagramViewportController { viewModel.viewport }

    var body: some View {
        VStack(spacing: 0) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            if viewModel.hasStagedEdits {
                Divider()
                PendingChangesBar(
                    summary: viewModel.stagedSummary,
                    isCommitting: viewModel.isSavingEdits,
                    onReview: review,
                    onDiscard: confirmDiscard,
                    onCommit: save
                )
            }
        }
        .task { await viewModel.loadDiagram() }
        .sheet(item: $viewModel.editSheet) { sheet in
            editSheet(sheet)
        }
    }

    @ViewBuilder
    private var content: some View {
        switch viewModel.loadState {
        case .loading:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Loading schema…"))))
                .gridStandInBackground()
        case .failed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Load the Diagram"),
                message: message,
                primary: PaneAction(String(localized: "Try Again"), identifier: "er-diagram-retry") {
                    Task { await viewModel.loadDiagram() }
                }
            )))
            .gridStandInBackground()
        case .loaded:
            ZStack(alignment: .bottomTrailing) {
                if viewModel.graph.nodes.isEmpty {
                    StatePane(.empty(PaneState.Empty(
                        title: String(localized: "No Tables"),
                        message: String(localized: "This schema has no tables to draw."),
                        systemImage: "tablecells"
                    )))
                    .gridStandInBackground()
                } else {
                    diagramCanvas
                }
                ERDiagramToolbar(
                    viewModel: viewModel,
                    viewport: viewport,
                    onExport: export,
                    onCopyMermaid: copyMermaid,
                    onBuildJoinQuery: buildJoinQuery
                )
            }
        }
    }

    // MARK: - Pending Changes

    private func save() {
        let viewModel = viewModel
        Task { _ = await viewModel.applyStagedEdits(coordinator: viewModel.coordinator) }
    }

    private func review() {
        let viewModel = viewModel
        guard let coordinator = viewModel.coordinator else { return }
        Task { await viewModel.previewStagedEdits(coordinator: coordinator) }
    }

    private func confirmDiscard() {
        let viewModel = viewModel
        Task { @MainActor in
            let confirmed = await AlertHelper.confirmDestructive(
                title: String(localized: "Discard Changes?"),
                message: String(localized: "The schema changes staged in this diagram will be lost."),
                confirmButton: String(localized: "Discard"),
                cancelButton: String(localized: "Cancel"),
                window: viewModel.coordinator?.contentWindow
            )
            if confirmed {
                viewModel.discardStagedEdits()
            }
        }
    }

    // MARK: - Edit Sheets

    @ViewBuilder
    private func editSheet(_ sheet: ERDiagramEditSheet) -> some View {
        let viewModel = viewModel
        switch sheet {
        case .addForeignKey(let draft):
            ERDiagramForeignKeySheet(
                draft: draft,
                tables: viewModel.referenceableTables,
                columns: { viewModel.columnNames(of: $0) },
                referencedKeyColumns: { viewModel.referencedKeyColumns(in: $0) },
                isNameTaken: { viewModel.isForeignKeyNameTaken($0) },
                dialect: ForeignKeyDialect.forType(viewModel.editingConnection?.type ?? .mysql),
                onAdd: { draft in
                    viewModel.editSheet = nil
                    viewModel.stageForeignKey(draft)
                },
                onCancel: { viewModel.editSheet = nil }
            )
        case .addColumn(let table):
            ERDiagramColumnSheet(
                table: table,
                mode: .add,
                databaseType: viewModel.editingConnection?.type ?? .mysql,
                isNameTaken: { viewModel.isColumnNameTaken($0, in: table) },
                onAdd: { column in
                    viewModel.editSheet = nil
                    viewModel.stageColumn(column, in: table)
                },
                onRename: { _ in },
                onCancel: { viewModel.editSheet = nil }
            )
        case .renameColumn(let table, let column):
            ERDiagramColumnSheet(
                table: table,
                mode: .rename(column),
                databaseType: viewModel.editingConnection?.type ?? .mysql,
                isNameTaken: { viewModel.isColumnNameTaken($0, in: table, ignoring: column) },
                onAdd: { _ in },
                onRename: { newName in
                    viewModel.editSheet = nil
                    viewModel.stageRename(of: column, to: newName, in: table)
                },
                onCancel: { viewModel.editSheet = nil }
            )
        }
    }

    // MARK: - Diagram Canvas

    // Built during `body`, so observation sees every model property the scene reads.
    private var diagramCanvas: some View {
        let scene = self.scene
        let actions = canvasActions
        return MagnifiableCanvasView(
            viewport: viewport,
            contentSize: viewModel.cachedCanvasSize,
            accessibilityIdentifier: "er-diagram-canvas",
            makeDocument: { ERDiagramSceneView() },
            updateDocument: { sceneView in
                sceneView.scene = scene
                sceneView.actions = actions
            }
        )
    }

    private var buildJoinQuery: (() -> Void)? {
        guard let onBuildJoinQuery else { return nil }
        let viewModel = viewModel
        return { onBuildJoinQuery(viewModel.selectedTableNames) }
    }

    private var canvasActions: ERDiagramCanvasActions {
        let viewModel = viewModel
        return ERDiagramCanvasActions(
            nodeAt: { viewModel.nodeId(at: $0) },
            select: { viewModel.selectNode($0) },
            beginDrag: { viewModel.beginDrag(at: $0) },
            updateDrag: { viewModel.updateDrag(translation: $0, currentPoint: $1) },
            endDrag: { viewModel.endDrag() },
            scrollBy: { viewModel.viewport.scrollBy($0) },
            copyImage: {
                guard let image = exportImage() else { return }
                ClipboardService.shared.writeImage(image)
            },
            toggleSelection: { viewModel.toggleSelection($0) },
            buildJoinQuery: buildJoinQuery,
            columnAt: { viewModel.columnHit(at: $0) },
            selectEdge: { viewModel.selectEdge($0) },
            openTable: { id in
                guard let table = viewModel.node(withId: id)?.tableName else { return }
                viewModel.openTable(table)
            },
            menuSections: { viewModel.menuSections(for: $0) },
            perform: { viewModel.perform($0) },
            canDeleteSelection: { viewModel.canDeleteSelection },
            deleteSelection: { viewModel.deleteSelection() },
            canLinkColumns: { viewModel.canLinkColumns },
            canLink: { viewModel.canLink(from: $0, to: $1) },
            linkColumns: { source, target in
                viewModel.beginForeignKey(from: source.tableName, column: source.columnName, to: target)
            }
        )
    }

    private var scene: ERDiagramScene {
        ERDiagramScene(
            nodes: viewModel.graph.nodes,
            edges: viewModel.graph.edges,
            nodeRects: viewModel.cachedNodeRects,
            nodeIndex: viewModel.graph.nodeIndex,
            clusterColors: nodeClusterColors(nodes: viewModel.graph.nodes),
            selectedNodeIds: viewModel.selectedNodeIds,
            selectedEdgeId: viewModel.selectedEdgeId,
            size: viewModel.cachedCanvasSize,
            connectsColumns: viewModel.connectsColumns
        )
    }

    // MARK: - Cluster Colors

    private func nodeClusterColors(nodes: [ERTableNode]) -> [UUID: NSColor] {
        guard !differentiateWithoutColor else { return [:] }
        var colors: [UUID: NSColor] = [:]
        for node in nodes {
            if let color = ERClusterPalette.color(for: node.clusterId) {
                colors[node.id] = color
            }
        }
        return colors
    }

    // MARK: - Export

    private func exportImage() -> NSImage? {
        ERDiagramSceneRenderer.image(
            scene,
            appearance: viewport.effectiveAppearance,
            scale: DiagramExporter.renderScale
        )
    }

    private var exportTitle: String {
        viewModel.schemaName.map { "\(viewModel.databaseName).\($0)" } ?? viewModel.databaseName
    }

    private func exportData(_ format: ERDiagramExportFormat) -> Data? {
        switch format {
        case .png:
            return ERDiagramSceneRenderer.pngData(
                scene,
                appearance: viewport.effectiveAppearance,
                scale: DiagramExporter.renderScale
            )
        case .svg:
            let svg = ERDiagramSceneRenderer.svgDocument(scene, appearance: viewport.effectiveAppearance, title: exportTitle)
            return Data(svg.utf8)
        case .pdf:
            return ERDiagramSceneRenderer.pdfData(scene, appearance: viewport.effectiveAppearance, title: exportTitle)
        case .mermaid:
            return Data(ERDiagramMermaidWriter.document(for: viewModel.graph).utf8)
        case .graphviz:
            return Data(ERDiagramDOTWriter.document(for: viewModel.graph).utf8)
        }
    }

    private func export(_ format: ERDiagramExportFormat) {
        DiagramExporter.save(
            exportData(format),
            contentType: format.contentType,
            formatName: format.name,
            defaultFileName: "er-diagram.\(format.fileExtension)",
            title: String(localized: "Export ER Diagram")
        )
    }

    private func copyMermaid() {
        ClipboardService.shared.writeText(ERDiagramMermaidWriter.markdownBlock(for: viewModel.graph))
    }
}
