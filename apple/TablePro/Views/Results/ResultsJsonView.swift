import SwiftUI
import TableProPluginKit

internal struct ResultsJsonView: View {
    // A document the editor and the tree can still draw. The toolbar says how many of the rows it shows.
    nonisolated static let maxRows = 50_000

    let tableRows: TableRows
    let selectedRowRuns: RowIDRuns
    let selectionRevision: Int
    let displayIDs: [RowID]?
    let deletedRowIDs: Set<RowID>
    let defaultedCells: [RowID: Set<Int>]
    let valueFilter: GridValueFilterState
    let dataRevision: Int
    let displayRevision: Int
    let columnLayout: ColumnLayoutState
    let onShowData: (@MainActor () -> Void)?

    @State private var viewMode: JSONViewMode
    @State private var treeSearchText = ""
    @State private var parsedTree: JSONTreeNode?
    @State private var parseError: JSONTreeParseError?
    @State private var prettyText = ""
    @State private var cachedJson = ""
    @State private var resolvedRowCount: Int
    @State private var heldBackDeletionCount = 0
    @State private var hasRendered = false
    @State private var renderedKey: RenderKey?

    init(
        tableRows: TableRows,
        selectedRowRuns: RowIDRuns,
        selectionRevision: Int,
        displayIDs: [RowID]?,
        deletedRowIDs: Set<RowID>,
        defaultedCells: [RowID: Set<Int>] = [:],
        valueFilter: GridValueFilterState,
        dataRevision: Int,
        displayRevision: Int,
        columnLayout: ColumnLayoutState,
        onShowData: (@MainActor () -> Void)? = nil
    ) {
        self.tableRows = tableRows
        self.selectedRowRuns = selectedRowRuns
        self.selectionRevision = selectionRevision
        self.displayIDs = displayIDs
        self.deletedRowIDs = deletedRowIDs
        self.defaultedCells = defaultedCells
        self.valueFilter = valueFilter
        self.dataRevision = dataRevision
        self.displayRevision = displayRevision
        self.columnLayout = columnLayout
        self.onShowData = onShowData
        self._viewMode = State(initialValue: AppSettingsManager.shared.editor.jsonViewerPreferredMode)
        self._resolvedRowCount = State(
            initialValue: min(
                selectedRowRuns.isEmpty ? (displayIDs?.count ?? tableRows.count) : selectedRowRuns.count,
                Self.maxRows
            )
        )
    }

    // Keyed on selectionRevision, not the selected ids: a million-row Select All moves one int, so the task is
    // not rekeyed on the identity set each SwiftUI pass, and the indices resolve off the main actor.
    private struct RenderKey: Equatable {
        let dataRevision: Int
        let displayRevision: Int
        let selectionRevision: Int
        let deletedRowIDs: Set<RowID>
        let defaultedCells: [RowID: Set<Int>]
        let valueFilter: GridValueFilterState
        let hiddenColumns: Set<String>
        let columnOrder: [String]?
    }

    private var renderKey: RenderKey {
        RenderKey(
            dataRevision: dataRevision,
            displayRevision: displayRevision,
            selectionRevision: selectionRevision,
            deletedRowIDs: deletedRowIDs,
            defaultedCells: defaultedCells,
            valueFilter: valueFilter,
            hiddenColumns: columnLayout.hiddenColumns,
            columnOrder: columnLayout.columnOrder
        )
    }

    // Deleted rows are left out of the document, so the count names them or they read as silently missing.
    private var rowCountText: String {
        let rowCount = tableRows.count
        if heldBackDeletionCount > 0 {
            return String(
                format: String(localized: "%1$d of %2$d rows, %3$d marked for deletion"),
                resolvedRowCount,
                rowCount,
                heldBackDeletionCount
            )
        }
        if resolvedRowCount == rowCount {
            return String(format: String(localized: "%d rows"), rowCount)
        }
        return String(format: String(localized: "%d of %d rows"), resolvedRowCount, rowCount)
    }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Divider()
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .task(id: renderKey) {
            await rebuild(for: renderKey)
        }
        .onChange(of: viewMode) { _ in
            AppSettingsManager.shared.editor.jsonViewerPreferredMode = viewMode
        }
    }

    // MARK: - Toolbar

    private var toolbar: some View {
        HStack(spacing: 8) {
            Text(rowCountText)
                .font(.caption)
                .foregroundStyle(.secondary)

            Spacer()

            Picker("View Mode", selection: $viewMode) {
                Text("Text").tag(JSONViewMode.text)
                Text("Tree").tag(JSONViewMode.tree)
            }
            .viewSwitcherStyle()
            .labelsHidden()
            .fixedSize()
            .accessibilityIdentifier("results-json-mode-picker")

            Spacer()

            Button {
                ClipboardService.shared.writeText(cachedJson)
                AccessibilityAnnouncement.post(String(localized: "Copied to clipboard"))
            } label: {
                Label(String(localized: "Copy JSON"), systemImage: "doc.on.doc")
            }
            .buttonStyle(.borderless)
            .controlSize(.small)
            .disabled(!hasRendered)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        if tableRows.rows.isEmpty {
            StatePane(ResultViewState.noRows(.json).paneState(showData: onShowData.map(ResultViewState.showData)))
                .valueStandInBackground()
        } else if !hasRendered {
            ProgressView()
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .valueStandInBackground()
        } else {
            switch viewMode {
            case .text:
                JSONCodeEditor(text: $prettyText, isEditable: false)
            case .tree:
                if let tree = parsedTree {
                    JSONTreeView(rootNode: tree, searchText: $treeSearchText)
                } else if let error = parseError {
                    treeErrorView(error)
                        .valueStandInBackground()
                } else {
                    treeErrorView(.invalidJSON)
                        .valueStandInBackground()
                }
            }
        }
    }

    private func treeErrorView(_ error: JSONTreeParseError) -> some View {
        UnavailableStateView {
            Label(
                error == .tooLarge
                    ? String(localized: "JSON Too Large")
                    : String(localized: "Invalid JSON"),
                systemImage: error == .tooLarge ? "doc.text" : "exclamationmark.triangle"
            )
        } description: {
            Text(
                error == .tooLarge
                    ? String(localized: "This JSON document is too large for tree view. Use text mode instead.")
                    : String(localized: "The text could not be parsed as JSON.")
            )
        }
    }

    // MARK: - JSON Generation

    // Kept per key: a connection switch re-runs task(id:) with the same key, and re-serializing rebuilds the whole tree.
    private func rebuild(for key: RenderKey) async {
        guard renderedKey != key else { return }
        let snapshot = tableRows
        let ids = displayIDs
        let runs = selectedRowRuns
        let deletedIDs = deletedRowIDs
        let defaulted = defaultedCells
        let layout = columnLayout

        let result = await Self.render(
            tableRows: snapshot,
            displayIDs: ids,
            selectedRowRuns: runs,
            deletedRowIDs: deletedIDs,
            defaultedCells: defaulted,
            columnLayout: layout
        )

        guard !Task.isCancelled else { return }
        cachedJson = result.json
        prettyText = result.pretty
        resolvedRowCount = result.resolvedCount
        heldBackDeletionCount = result.skippedDeletedCount
        switch result.parseResult {
        case .success(let node):
            parsedTree = node
            parseError = nil
        case .failure(let error):
            parsedTree = nil
            parseError = error
        }
        hasRendered = true
        renderedKey = key
    }

    struct RenderedJson {
        let json: String
        let pretty: String
        let resolvedCount: Int
        let skippedDeletedCount: Int
        let parseResult: Result<JSONTreeNode, JSONTreeParseError>

        static var cancelled: RenderedJson {
            RenderedJson(json: "", pretty: "", resolvedCount: 0, skippedDeletedCount: 0, parseResult: .failure(.invalidJSON))
        }
    }

    // Off the main actor and in the caller's task, so a newer render key cancels the render it replaces. The
    // selected display indices resolve here from the runs, so Select All on a million rows does no main-thread work.
    @concurrent
    nonisolated static func render(
        tableRows: TableRows,
        displayIDs: [RowID]?,
        selectedRowRuns: RowIDRuns,
        deletedRowIDs: Set<RowID>,
        defaultedCells: [RowID: Set<Int>],
        columnLayout: ColumnLayoutState
    ) async -> RenderedJson {
        let selectedIndices = Set(
            DataGridRowOrder(filteredIDs: displayIDs, revision: 0).displayIndexes(ofRuns: selectedRowRuns, in: tableRows)
        )
        return computeJson(
            tableRows: tableRows,
            displayIDs: displayIDs,
            selectedIndices: selectedIndices,
            deletedRowIDs: deletedRowIDs,
            defaultedCells: defaultedCells,
            columnLayout: columnLayout,
            isCancelled: { Task.isCancelled }
        )
    }

    // Same serializer as Copy as JSON. A cancelled call returns early with an empty result the caller drops.
    nonisolated static func computeJson(
        tableRows: TableRows,
        displayIDs: [RowID]?,
        selectedIndices: Set<Int>,
        deletedRowIDs: Set<RowID> = [],
        defaultedCells: [RowID: Set<Int>] = [:],
        columnLayout: ColumnLayoutState,
        isCancelled: () -> Bool = { false }
    ) -> RenderedJson {
        let output = ResultJsonSerializer.serialize(
            tableRows: tableRows,
            displayIDs: displayIDs,
            selectedDisplayIndices: selectedIndices,
            deletedRowIDs: deletedRowIDs,
            defaultedCells: defaultedCells,
            columns: .fromColumnLayout(columnLayout, columns: tableRows.columns),
            maxRows: maxRows,
            isCancelled: isCancelled
        )
        guard !isCancelled() else { return .cancelled }
        let pretty = output.isIndented ? output.json : (output.json.prettyPrintedAsJson() ?? output.json)
        guard !isCancelled() else { return .cancelled }
        return RenderedJson(
            json: output.json,
            pretty: pretty,
            resolvedCount: output.rowCount,
            skippedDeletedCount: output.skippedDeletedCount,
            parseResult: JSONTreeDocument.parse(output.json)
        )
    }
}
