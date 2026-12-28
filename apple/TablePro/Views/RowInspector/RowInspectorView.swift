//
//  RowInspectorView.swift
//  TablePro
//

import SwiftUI
import TableProUIModels

// The window's inspector: the selected row in one of two renderings, a structure definition's form while a
// Structure view or a Create Table tab is on screen, or the selected step while a query plan is. No navigation: a structured value grows in place and the
// pop-out windows take anything larger.
internal struct RowInspectorView: View {
    @ObservedObject private var state: RowInspectorState
    private let paneState: TrailingPaneState
    private let connection: DatabaseConnection

    @Environment(\.commandActions) private var commandActions

    internal init(paneState: TrailingPaneState, connection: DatabaseConnection) {
        _state = ObservedObject(wrappedValue: paneState.inspector)
        self.paneState = paneState
        self.connection = connection
    }

    // Read on every render, so a driver that reconnected to another build shows it with the next refresh.
    private var server: ServerIdentityPresentation? {
        DatabaseManager.shared.driver(for: connection.id)?.serverIdentity.map(ServerIdentityPresentation.init)
    }

    private var context: RowInspectorContext { state.context }

    var body: some View {
        VStack(spacing: 0) {
            if let history = state.historyInspection {
                HistoryInspectorView(inspection: history)
            } else if let structure = context.structure {
                StructureInspectorView(source: structure, tableMetadata: context.tableMetadata, server: server)
            } else if let queryPlan = context.queryPlan {
                QueryPlanInspectorView(source: queryPlan)
            } else if let object = context.object {
                ObjectInspectorView(source: object, server: server)
            } else if let chart = context.chart {
                ResultChartInspectorView(model: chart.model)
            } else if let liveMessage = context.liveMessage {
                LiveMessageTabInspector(tabId: liveMessage.tabId)
            } else {
                InspectorSubjectView(subject: context.subject)
                if state.offeredRendering != nil {
                    renderingSwitcher
                }
                if let failure = state.valueReadFailure, let presentation = state.shownValueReadFailure {
                    ErrorNoticeBar(presentation: presentation) { action in
                        perform(action) { commandActions?.retryInspectorValues(failure) }
                    }
                }
                content
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    // Shown only while `RowInspectorState.offeredRendering` has a value, so the selected segment is the rendering on screen.
    private var renderingSwitcher: some View {
        HStack(spacing: 0) {
            Spacer(minLength: 0)
            Picker(String(localized: "Inspector View"), selection: $state.viewMode) {
                ForEach(InspectorViewMode.allCases, id: \.self) { mode in
                    Text(mode.localizedTitle).tag(mode)
                }
            }
            .labelsHidden()
            .viewSwitcherStyle()
            .fixedSize()
            .accessibilityIdentifier("inspector-rendering")
            Spacer(minLength: 0)
        }
        .padding(.horizontal, InspectorMetrics.horizontalInset)
        .padding(.vertical, 6)
    }

    private func perform(_ action: RecoveryAction, retry: @escaping @MainActor () -> Void) {
        RecoveryActionPerformer.perform(action, connection: connection, retry: retry)
    }

    // The field list stays mounted and hidden: its search, expansion, focus and scroll position would not survive
    // a rebuild, and a rebuild makes a row per column. The JSON rendering keeps its state in `jsonViewModel`.
    @ViewBuilder
    private var content: some View {
        if context.hasRow {
            ZStack(alignment: .topLeading) {
                fieldsMode
                    .opacity(showsFields ? 1 : 0)
                    .allowsHitTesting(showsFields)
                    // Neither opacity nor hit-testing stops the keyboard: a focused field behind the JSON view
                    // would go on staging cell changes that Save commits unseen.
                    .disabled(!showsFields)
                    .accessibilityHidden(!showsFields)

                if !showsFields {
                    jsonMode
                }
            }
        } else if let metadata = context.tableMetadata {
            TableInfoView(metadata: metadata, server: server)
        } else if let failure = context.tableInfoFailure {
            StatePane(PaneState.failed(failure) { action in
                perform(action) { commandActions?.retryTableInfo() }
            })
        } else if let server {
            VStack(spacing: 0) {
                InspectorServerSection(server: server)
                    .padding(.horizontal, InspectorMetrics.horizontalInset)
                    .padding(.vertical, 12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                emptyState
            }
        } else {
            emptyState
        }
    }

    private var showsFields: Bool {
        state.showsFields
    }

    private var fieldsMode: some View {
        InspectorFieldListView(
            editState: state.editState,
            isEditable: context.isEditable && !context.isRowDeleted,
            databaseType: connection.type,
            onPopOut: popOut,
            onFollowForeignKey: { value, reference in
                commandActions?.followForeignKey(value: value, reference: reference)
            }
        )
    }

    private var jsonMode: some View {
        JSONRowInspectorView(
            viewModel: state.jsonViewModel,
            snapshot: context.jsonRow,
            onOpenReferencedTable: { reference, value in
                commandActions?.followForeignKey(value: value, reference: reference)
            }
        )
    }

    // The inspector's own glyph, not `sidebar.right`, which the not-connected state draws.
    private var emptyState: some View {
        UnavailableStateView(
            String(localized: "No Row Selected"),
            systemImage: TrailingPaneSurface.inspector.symbolName,
            description: Text(String(localized: "Select a row to see its fields"))
        )
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func popOut(field: FieldEditState, text: String, kind: FieldEditorKind) {
        let isEditable = context.isEditable && !context.isRowDeleted && !field.isServerOwned
        // Held when it opens, not looked up per keystroke: the window outlives the selection and the tab it opened on.
        let session = isEditable ? InspectorPopOutSession(editState: state.editState, columnIndex: field.columnIndex) : nil

        let subtitle = Self.windowSubtitle(for: context.subject)
        switch InspectorPopOutWindow.resolve(for: kind, geometryShowsMap: Self.geometryShowsMap(text, kind: kind)) {
        case .map(let source):
            GeometryMapWindowController.open(text: text, source: source, columnName: field.columnName, subtitle: subtitle)
        case .image(let format):
            CellImageWindowController.open(
                data: text.storedBytes,
                format: format,
                sourceKind: ImageFieldView.sourceKind(for: field.columnTypeEnum),
                columnName: field.columnName,
                subtitle: subtitle
            )
        case .json:
            let stage: ((String) -> ValueStageResult)? = session.map { session in
                // The session compares the draft with what it staged last; this keeps the layout the value opened with.
                { draft in session.commit(JsonReindenter.staged(draft, keepingLayoutOf: text)) }
            }
            let window = JSONViewerWindowController.open(
                session: ValueEditSession(value: text, format: .json, stage: stage),
                columnName: field.columnName,
                subtitle: subtitle
            )
            session?.attach(window, openedFrom: paneState)
        case .php:
            PhpViewerWindowController.open(text: text, columnName: field.columnName, subtitle: subtitle)
        case .binary(let format):
            let holdsBytes = BinaryValueBytes.holdsBytes(columnType: field.columnTypeEnum, isBinaryValue: field.isBinaryValue)
            BinaryValueViewerWindowController.open(
                data: BinaryValueBytes.data(of: text, holdsBytes: holdsBytes) ?? text.storedBytes,
                format: format,
                columnName: field.columnName,
                subtitle: subtitle
            )
        case .text:
            let stage: ((String) -> ValueStageResult)? = session.map { session in { session.commit($0) } }
            let window = TextViewerWindowController.open(
                session: ValueEditSession(value: text, format: .text, stage: stage),
                columnName: field.columnName,
                subtitle: subtitle
            )
            session?.attach(window, openedFrom: paneState)
        }
    }

    // The field shows its map for a value that draws and its Text segment otherwise; a value too large to read here
    // opens on the map window, which reads it off the main thread.
    static func geometryShowsMap(_ text: String, kind: FieldEditorKind) -> Bool {
        guard case .geometry(let descriptor) = kind else { return false }
        guard GeometryFieldPreview.readsSynchronously(text) else { return true }
        if case .drawable = GeometryFieldPreview.make(text: text, source: descriptor.source, state: .value(text)) {
            return true
        }
        return false
    }

    static func windowSubtitle(for subject: InspectorSubject) -> String? {
        switch subject {
        case .tableRow(let table, let position):
            return SecondaryWindowShell.locationSubtitle(table: table, row: position.map(\.index))
        case .multipleRows(let table, _), .tableOnly(let table):
            return SecondaryWindowShell.locationSubtitle(table: table, row: nil)
        case .definition, .empty:
            return nil
        }
    }
}

// The inspector's header, in the pane's top bar over the row.
internal struct InspectorPaneHeader: View {
    @ObservedObject private var state: RowInspectorState
    private let paneState: TrailingPaneState

    internal init(paneState: TrailingPaneState) {
        _state = ObservedObject(wrappedValue: paneState.inspector)
        self.paneState = paneState
    }

    var body: some View {
        TrailingPaneHeaderView(
            surface: .inspector,
            paneState: paneState,
            inspectorRendering: state.offeredRendering,
            showsQueryPlan: state.shownQueryPlan != nil
        ) { section in
            menuSection(section)
        }
    }

    @ViewBuilder
    private func menuSection(_ section: TrailingPaneMenuSection) -> some View {
        switch section {
        case .jsonReading:
            JSONReadingCommands(viewModel: state.jsonViewModel)
        case .queryPlanStep:
            if let source = state.shownQueryPlan {
                QueryPlanStepCommands(source: source)
            }
        case .conversations, .clearRecents:
            EmptyView()
        }
    }
}

// A geometry field opens the window of the segment it shows: the map, or its Text editor's window.
internal enum InspectorPopOutWindow: Equatable {
    case map(GeometryFieldSource)
    case image(CellImageFormat)
    case json
    case php
    case binary(BinaryValueFormat)
    case text

    internal static func resolve(for kind: FieldEditorKind, geometryShowsMap: Bool = false) -> InspectorPopOutWindow {
        // No text window edits bytes: it would write WKB back as text, so a binary geometry opens its map, read-only.
        if case .geometry(let descriptor) = kind, geometryShowsMap || descriptor.textEditor == .hex {
            return .map(descriptor.source)
        }
        switch kind {
        case .image(let format):
            return .image(format)
        case .json:
            return .json
        case .phpSerialized:
            return .php
        case .binaryValue(let format):
            return .binary(format)
        case .geometry(let descriptor):
            return resolve(for: descriptor.textEditorKind)
        case .multiLine, .singleLine, .blobHex, .boolean, .enumPicker, .setPicker, .arrayElements, .vector:
            return .text
        }
    }
}

// The JSON rendering's commands in the pane header's menu. Its own view so it observes the reader's model, which
// the inspector does not.
private struct JSONReadingCommands: View {
    @ObservedObject var viewModel: JSONRowInspectorViewModel

    var body: some View {
        Button(String(localized: "Copy Visible")) { viewModel.copyVisible() }
        // The lines take no selection, so the menu names the one to copy from.
        copyMenu(String(localized: "Copy Key"), texts: viewModel.visibleKeys)
        copyMenu(String(localized: "Copy Link"), texts: viewModel.visibleLinks)
        Divider()
        Button(String(localized: "Collapse All")) { viewModel.collapseAll() }
        Button(String(localized: "Expand All")) { viewModel.expandAll() }
        Divider()
        Toggle(
            String(localized: "Always Expand Foreign Keys"),
            isOn: Binding(
                get: { viewModel.alwaysExpandForeignKeys },
                set: { viewModel.setAlwaysExpandForeignKeys($0) }
            )
        )
    }

    private func copyMenu(_ title: String, texts: [String]) -> some View {
        Menu(title) {
            ForEach(texts, id: \.self) { text in
                Button(Self.itemTitle(text)) { ClipboardService.shared.writeText(text) }
            }
        }
        .disabled(texts.isEmpty)
    }

    private static func itemTitle(_ text: String) -> String {
        guard text.count > itemTitleLimit else { return text }
        return String(text.prefix(itemTitleLimit)) + "…"
    }

    private static let itemTitleLimit = 60
}
