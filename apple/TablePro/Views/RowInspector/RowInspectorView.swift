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
            TrailingPaneHeaderView(
                surface: .inspector,
                paneState: paneState,
                inspectorRendering: offeredRendering
            ) { section in
                menuSection(section)
            }
            if let history = state.historyInspection {
                HistoryInspectorView(inspection: history)
            } else if let structure = context.structure {
                StructureInspectorView(source: structure, tableMetadata: context.tableMetadata, server: server)
            } else if let queryPlan = context.queryPlan {
                QueryPlanInspectorView(source: queryPlan)
            } else {
                InspectorSubjectView(subject: context.subject)
                if offeredRendering != nil {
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

    @ViewBuilder
    private func menuSection(_ section: TrailingPaneMenuSection) -> some View {
        switch section {
        case .jsonReading:
            JSONReadingCommands(viewModel: state.jsonViewModel)
        case .conversations, .clearRecents:
            EmptyView()
        }
    }

    // Shown only while `offeredRendering` has a value, so the selected segment is the rendering on screen.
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

    // Only a data row can be drawn both ways; a structure definition or a pane with no row offers no choice.
    private var offeredRendering: InspectorViewMode? {
        guard state.historyInspection == nil, context.structure == nil, context.queryPlan == nil,
              context.hasRow, context.jsonRow != nil else { return nil }
        return showsFields ? .fields : .json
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
        state.viewMode == .fields || context.jsonRow == nil
    }

    private var fieldsMode: some View {
        InspectorFieldListView(
            editState: state.editState,
            isEditable: context.isEditable && !context.isRowDeleted,
            databaseType: connection.type,
            onPopOut: popOut,
            onFollowForeignKey: { value, info in
                commandActions?.followForeignKey(value: value, info: info)
            }
        )
    }

    private var jsonMode: some View {
        JSONRowInspectorView(
            viewModel: state.jsonViewModel,
            snapshot: context.jsonRow,
            onOpenReferencedTable: { reference, value in
                commandActions?.openForeignKeyTable(reference: reference, value: value)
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

        switch InspectorPopOutWindow.resolve(for: kind) {
        case .json:
            let stage: ((String) -> ValueStageResult)? = session.map { session in
                { draft in
                    // A layout-only change of the value it opened on writes nothing.
                    guard let value = JSONViewerWindowController.valueToCommit(saved: draft, baseline: text) else {
                        return .staged
                    }
                    return session.commit(value)
                }
            }
            let window = JSONViewerWindowController.open(
                session: ValueEditSession(value: text, format: .json, stage: stage),
                columnName: field.columnName
            )
            session?.attach(window, openedFrom: paneState)
        case .php:
            PhpViewerWindowController.open(text: text, columnName: field.columnName)
        case .binary(let format):
            let holdsBytes = BinaryValueBytes.holdsBytes(columnType: field.columnTypeEnum, isBinaryValue: field.isBinaryValue)
            BinaryValueViewerWindowController.open(
                data: BinaryValueBytes.data(of: text, holdsBytes: holdsBytes) ?? text.storedBytes,
                format: format,
                columnName: field.columnName
            )
        case .text:
            let stage: ((String) -> ValueStageResult)? = session.map { session in { session.commit($0) } }
            let window = TextViewerWindowController.open(
                session: ValueEditSession(value: text, format: .text, stage: stage),
                columnName: field.columnName
            )
            session?.attach(window, openedFrom: paneState)
        }
    }
}

// A geometry field's map opens its own window; its Text segment goes where that editor's kind would.
internal enum InspectorPopOutWindow: Equatable {
    case json
    case php
    case binary(BinaryValueFormat)
    case text

    internal static func resolve(for kind: FieldEditorKind) -> InspectorPopOutWindow {
        switch kind {
        case .json:
            return .json
        case .phpSerialized:
            return .php
        case .binaryValue(let format):
            return .binary(format)
        case .geometry(let descriptor):
            return resolve(for: descriptor.textEditorKind)
        case .multiLine, .singleLine, .blobHex, .image, .boolean, .enumPicker, .setPicker, .arrayElements, .vector:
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
}
