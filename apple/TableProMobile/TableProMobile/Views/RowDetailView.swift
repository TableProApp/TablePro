import SwiftUI
import TableProDatabase
import TableProModels

struct RowDetailView: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(ScenePresenter.self) private var presenter: ScenePresenter?
    @State private var fkPreviewItem: FKPreviewItem?
    @State private var hapticSuccess = false
    @State private var hapticError = false
    @State private var hapticSelection = 0
    @State private var showSaveConfirmation = false
    @State private var jsonEditorField: IndexedRow<String>?
    @State private var jsonViewerRoute: JSONValueViewer.Route?
    @State private var fullValueRoute: FullValueRoute?
    @State private var sharedRow: SharedText?
    let viewModel: RowDetailViewModel
    // Passed in, not read from the environment: on iPhone the collapsed split view pushes this screen without the
    // objects set on the detail column's stack (scripts/probes/check-collapsed-split-environment.sh).
    let coordinator: ConnectionCoordinator
    var hold: SceneEditorHold?
    // Set where the row shares the screen with its grid, which already shows the connection's state and transaction.
    var beside: RowBesideGrid?
    var sharedJSONEditor: Binding<IndexedRow<String>?>?

    var body: some View {
        @Bindable var viewModel = viewModel
        return Group {
            if viewModel.isEditing {
                rowContent(at: viewModel.currentIndex)
            } else {
                TabView(selection: $viewModel.currentIndex) {
                    ForEach(viewModel.rows.indices, id: \.self) { index in
                        rowContent(at: index)
                            .tag(index)
                    }
                }
                .tabViewStyle(.page(indexDisplayMode: .never))
            }
        }
        .background(Color(.systemGroupedBackground))
        .onChange(of: viewModel.currentIndex) {
            hapticSelection += 1
            closeValueScreens()
        }
        // Beside the grid another page's row can take this one's place.
        .onChange(of: ObjectIdentifier(viewModel)) { closeValueScreens() }
        // The saved values in the fields and the success haptic say it; VoiceOver hears it.
        .onChange(of: viewModel.showSaveSuccess) { _, saved in
            guard saved else { return }
            AccessibilityNotification.Announcement(String(localized: "Row updated")).post()
        }
        .bottomSafeAreaBar {
            if viewModel.isEditing {
                pendingBar
            } else if viewModel.showsRowNavigator {
                rowNavigator
            }
        }
        .transactionBar(for: coordinator, isEnabled: beside == nil)
        // Beside the grid the row follows the page the grid reads again.
        .leavesAfterRollBack(
            of: coordinator, isTableRow: viewModel.table != nil && beside == nil, isEditing: viewModel.isEditing
        )
        .holdsScene(withUnsavedChanges: viewModel.hasUnsavedEdits, using: hold)
        .modifier(RowDetailChrome(
            isBeside: beside != nil, isEditing: viewModel.isEditing,
            title: beside == nil ? viewModel.table?.name ?? Self.rowTitle : Self.rowTitle,
            coordinator: coordinator, leading: leadingButton, actions: actionButtons,
            jsonViewerRoute: $jsonViewerRoute, fullValueRoute: $fullValueRoute, fullValue: fullValueScreen(_:)
        ))
        .onAppear { presenter?.noteUse(of: .detail) }
        .shareSheet(for: $sharedRow)
        .sensoryFeedback(.success, trigger: hapticSuccess)
        .sensoryFeedback(.error, trigger: hapticError)
        .sensoryFeedback(.selection, trigger: hapticSelection)
        .alert(
            viewModel.operationError?.title ?? "",
            isPresented: Binding(
                get: { viewModel.operationError != nil },
                set: { if !$0 { viewModel.operationError = nil } }
            )
        ) {
            Button("OK", role: .cancel) {}
        } message: {
            if let recovery = viewModel.operationError?.recovery {
                Text(verbatim: "\(viewModel.operationError?.message ?? "") \(recovery)")
            } else {
                Text(viewModel.operationError?.message ?? "")
            }
        }
        .alert("Save Changes?", isPresented: $showSaveConfirmation) {
            Button(String(localized: "Save")) {
                Task { await executePendingSave() }
            }
            Button(String(localized: "Cancel"), role: .cancel) {}
        } message: {
            Text(String(format: String(localized: "This will update a row in %@. Continue?"), viewModel.table?.name ?? ""))
        }
        .foreignKeyPreview(
            item: $fkPreviewItem,
            session: viewModel.session,
            // A query result's row opens no referenced table.
            coordinator: viewModel.table == nil ? nil : coordinator,
            databaseType: viewModel.databaseType,
            allowsOpen: !viewModel.isEditing
        )
        .sheet(item: sharedJSONEditor ?? $jsonEditorField) { field in
            JSONValueEditorSheet(field: field, of: viewModel)
        }
        .environment(coordinator)
    }

    // The row navigator at the foot says which row of the page it is.
    private static let rowTitle = String(localized: "Row")

    @ViewBuilder
    private var actionButtons: some View {
        Menu {
            CopyShareMenu(databaseType: viewModel.databaseType, arrangement: .sections, shared: $sharedRow) { format in
                guard let text = viewModel.exportCurrentRow(as: format) else {
                    hapticError.toggle()
                    throw CancellationError()
                }
                return text
            }
        } label: {
            Label("Share", systemImage: "square.and.arrow.up")
        }
        if viewModel.canEdit, !viewModel.isEditing {
            Button { viewModel.startEditing() } label: {
                Label("Edit", systemImage: "pencil")
            }
        }
    }

    @ViewBuilder
    private var leadingButton: some View {
        if viewModel.isEditing {
            DiscardChangesCancelButton(hasChanges: viewModel.hasUnsavedEdits) {
                viewModel.cancelEditing()
            }
            .disabled(viewModel.isSaving)
        } else if let beside {
            CloseButton(action: beside.close)
        }
    }

    private func fullValueScreen(_ route: FullValueRoute) -> FullValueScreen {
        FullValueScreen(
            title: viewModel.columns.indices.contains(route.column) ? viewModel.columns[route.column].name : "",
            text: viewModel.completeValue(forRow: route.row, at: route.column) ?? ""
        )
    }

    // What they show belongs to the row that was here.
    private func closeValueScreens() {
        jsonViewerRoute = nil
        fullValueRoute = nil
    }

    // Beside the grid the referenced table opens on the grid's own stack, not in the narrow column.
    private func preview(_ reference: ForeignKeyReference) {
        if let previewReference = beside?.previewReference {
            previewReference(reference)
        } else {
            fkPreviewItem = FKPreviewItem(reference: reference)
        }
    }

    // The one Save while editing: it names how many fields go to the server, as the Mac's pending bar does.
    private var pendingBar: some View {
        let count = viewModel.editedFieldCount
        return Button {
            Task { await handleSave() }
        } label: {
            ZStack {
                Text(Self.saveTitle(count: count))
                    .opacity(viewModel.isSaving ? 0 : 1)
                if viewModel.isSaving {
                    ProgressView()
                }
            }
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
        .controlSize(.large)
        .keyboardShortcut("s", modifiers: .command)
        .disabled(count == 0 || viewModel.isSaving || viewModel.hasInvalidJSONEdit)
        .padding(.horizontal)
        .padding(.vertical, 8)
    }

    // Two keys rather than inflection markup, as the Mac's pending bar: markup reads verbatim where a catalog lacks it.
    static func saveTitle(count: Int) -> String {
        switch count {
        case 0: String(localized: "Save")
        case 1: String(localized: "Save 1 Change")
        default: String(format: String(localized: "Save %lld Changes"), Int64(count))
        }
    }

    private var rowNavigator: some View {
        PagingBar(
            previousTitle: "Previous Row",
            nextTitle: "Next Row",
            canGoPrevious: viewModel.canGoToPreviousRow,
            canGoNext: viewModel.canGoToNextRow,
            onPrevious: viewModel.goToPreviousRow,
            onNext: viewModel.goToNextRow
        ) {
            Text("\(viewModel.currentIndex + 1) of \(viewModel.rows.count)")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .fixedSize()
        }
    }

    @ViewBuilder
    private func rowContent(at rowIndex: Int) -> some View {
        let row = viewModel.row(at: rowIndex)
        let cells = viewModel.cells(at: rowIndex)
        let values = viewModel.isEditing ? viewModel.editedValues : row
        List {
            ForEach(0..<min(viewModel.columns.count, values.count), id: \.self) { index in
                let column = viewModel.columns[index]
                let value = values[index]
                let isPK = viewModel.isPrimaryKey(at: index)
                let takesEdits = viewModel.isEditing && viewModel.takesEdits(at: index)
                Section {
                    if takesEdits {
                        editableField(index: index, columnName: column.name, value: value)
                        if viewModel.isJSON(at: index) {
                            editJSONButton(index: index)
                        }
                    } else {
                        let jsonText = viewModel.jsonText(forRow: rowIndex, at: index)
                        let longValue = viewModel.longValue(forRow: rowIndex, at: index)
                        fieldContent(
                            value: longValue.map { RowDetailViewModel.excerpt(of: $0) } ?? value,
                            jsonPreview: viewModel.isJSON(at: index) ? jsonText : nil
                        )
                            .contextMenu {
                                if let value = viewModel.completeValue(forRow: rowIndex, at: index) {
                                    Button {
                                        ClipboardExporter.copyToClipboard(value)
                                    } label: {
                                        Label("Copy Value", systemImage: "doc.on.doc")
                                    }
                                }
                                Button {
                                    ClipboardExporter.copyToClipboard(column.name)
                                } label: {
                                    Label("Copy Column Name", systemImage: "textformat")
                                }
                            }
                        if let jsonText {
                            Button {
                                jsonViewerRoute = JSONValueViewer.Route(title: column.name, text: jsonText)
                            } label: {
                                Label("View as JSON", systemImage: "curlybraces")
                            }
                        } else if longValue != nil {
                            Button {
                                fullValueRoute = FullValueRoute(row: rowIndex, column: index)
                            } label: {
                                Label("View Full Value", systemImage: "doc.plaintext")
                            }
                        }
                        if viewModel.isShownInPart(forRow: rowIndex, at: index) {
                            Text("Shown in part. Run a query that returns fewer rows or columns to see it in full.")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                        if index < cells.count, cells[index].isLoadable,
                           !viewModel.hasOverride(forRow: rowIndex, cellIndex: index) {
                            lazyLoadButton(cell: cells[index], rowIndex: rowIndex, cellIndex: index)
                        }
                        if let fk = viewModel.foreignKeys.first(where: { $0.column == column.name }),
                           let reference = ForeignKeyReference.make(
                               forColumn: column.name, foreignKeys: viewModel.foreignKeys,
                               columns: viewModel.columns, cells: cells, sourceSchema: viewModel.schema,
                               sourceDatabase: viewModel.database
                           ) {
                            Button {
                                preview(reference)
                            } label: {
                                HStack(spacing: 4) {
                                    Image(systemName: "arrow.right.circle.fill")
                                        .font(.footnote)
                                    Text("\(fk.referencedTable).\(fk.referencedColumn)")
                                        .font(.footnote)
                                }
                                .foregroundStyle(.tint)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                } header: {
                    FieldHeader(
                        column: column, isPrimaryKey: isPK, isReadOnly: viewModel.isEditing && !takesEdits
                    )
                }
            }
        }
        .listStyle(.insetGrouped)
        // Off the window's edge the list keeps no leading margin of its own.
        .contentMargins(.horizontal, beside == nil ? nil : 20, for: .scrollContent)
        .scrollDismissesKeyboard(.interactively)
    }

    @ViewBuilder
    private func lazyLoadButton(cell: Cell, rowIndex: Int, cellIndex: Int) -> some View {
        if let ref = cell.fullValueRef, viewModel.supportsLazyLoading {
            Button {
                Task { await viewModel.loadFullValue(ref: ref, forRow: rowIndex, cellIndex: cellIndex) }
            } label: {
                HStack(spacing: 4) {
                    if viewModel.loadingCell == cellIndex {
                        ProgressView().controlSize(.small)
                    } else {
                        Image(systemName: "arrow.down.circle")
                            .font(.footnote)
                    }
                    Text("Load Full Value")
                        .font(.footnote)
                }
                .foregroundStyle(.tint)
            }
            .buttonStyle(.plain)
            .disabled(viewModel.loadingCell != nil)
        }
    }

    private func editableField(index: Int, columnName: String, value: String?) -> some View {
        let textBinding = Binding<String>(
            get: {
                guard index < viewModel.editedValues.count else { return "" }
                return viewModel.editedValues[index] ?? ""
            },
            set: { newValue in viewModel.setEditedValue(newValue, at: index) }
        )

        let isNull = index < viewModel.editedValues.count ? viewModel.editedValues[index] == nil : true
        let offersNull = viewModel.isNullable(at: index) || isNull

        // At the largest text sizes the button takes the width the value needs.
        let layout = dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading))
            : AnyLayout(HStackLayout())

        return layout {
            if isNull {
                Text("NULL")
                    .font(.body)
                    .foregroundStyle(.secondary)
                    .italic()
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else if viewModel.isJSON(at: index) {
                if let value, !value.isEmpty {
                    JSONFieldPreview(text: value)
                } else {
                    Spacer(minLength: 0)
                }
            } else {
                LiteralTextField("Value", text: textBinding)
                    .accessibilityLabel(Text(verbatim: columnName))
            }

            if offersNull {
                NullToggle(columnName: columnName, isNull: isNull) {
                    viewModel.toggleNull(at: index)
                }
            }
        }
    }

    private func editJSONButton(index: Int) -> some View {
        Button {
            let text = index < viewModel.editedValues.count ? viewModel.editedValues[index] : nil
            let field = IndexedRow(id: index, values: text ?? "")
            if let beside {
                beside.editJSON(field)
            } else if let sharedJSONEditor {
                sharedJSONEditor.wrappedValue = field
            } else {
                jsonEditorField = field
            }
        } label: {
            Label("Edit JSON…", systemImage: "pencil")
        }
    }

    @ViewBuilder
    private func fieldContent(value: String?, jsonPreview: String? = nil) -> some View {
        if let jsonPreview {
            JSONFieldPreview(text: jsonPreview)
        } else if let value {
            Text(verbatim: value)
                .font(.body)
                .textSelection(.enabled)
        } else {
            Text(verbatim: "NULL")
                .font(.body)
                .foregroundStyle(.secondary)
                .italic()
        }
    }

    private func handleSave() async {
        let success: Bool
        do {
            success = try await coordinator.track(failed: { _ in viewModel.operationError != nil }) {
                await viewModel.saveChanges()
            }
        } catch {
            refused(error)
            return
        }
        if viewModel.pendingWriteConfirmation {
            showSaveConfirmation = true
            return
        }
        if success {
            hapticSuccess.toggle()
        } else {
            hapticError.toggle()
        }
    }

    private func executePendingSave() async {
        let success: Bool
        do {
            success = try await coordinator.track(failed: { _ in viewModel.operationError != nil }) {
                await viewModel.executePendingSave()
            }
        } catch {
            refused(error)
            return
        }
        if success {
            hapticSuccess.toggle()
        } else {
            hapticError.toggle()
        }
    }

    // An import holds the session, so nothing was sent.
    private func refused(_ error: any Error) {
        viewModel.operationError = ConnectionCoordinator.refusal(for: error)
        hapticError.toggle()
    }
}

// The type goes under a name that would wrap beside it.
private struct FieldHeader: View {
    let column: ColumnInfo
    let isPrimaryKey: Bool
    let isReadOnly: Bool

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 6) {
                name
                Spacer()
                MetadataBadge(column.typeName)
            }
            VStack(alignment: .leading, spacing: 4) {
                name
                MetadataBadge(column.typeName)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var name: some View {
        HStack(spacing: 6) {
            if isPrimaryKey {
                Image(systemName: "key.fill")
                    .font(.caption2)
                    .foregroundStyle(.orange)
            }
            Text(column.name)
            if isReadOnly {
                Text("Read-Only")
                    .font(.caption2)
                    .foregroundStyle(Color.secondary)
            }
        }
    }
}

// Names the cell rather than carrying its text, so the route stays cheap to compare.
private struct FullValueRoute: Hashable, Identifiable {
    let row: Int
    let column: Int

    var id: Self { self }
}

// The title, the buttons and the screens for a long value. On its own screen the row has the navigation bar. Beside the
// grid that bar is the grid's, so the row draws its buttons above itself and opens a long value in a sheet.
private struct RowDetailChrome<Leading: View, Actions: View>: ViewModifier {
    let isBeside: Bool
    let isEditing: Bool
    let title: String
    let coordinator: ConnectionCoordinator
    let leading: Leading
    let actions: Actions
    @Binding var jsonViewerRoute: JSONValueViewer.Route?
    @Binding var fullValueRoute: FullValueRoute?
    let fullValue: (FullValueRoute) -> FullValueScreen

    func body(content: Content) -> some View {
        if isBeside {
            content
                .topSafeAreaBar { header }
                .sheet(item: $jsonViewerRoute) { route in
                    ValueSheet { JSONValueViewer(route: route) }
                }
                .sheet(item: $fullValueRoute) { route in
                    ValueSheet { fullValue(route) }
                }
        } else {
            content
                .navigationBarBackButtonHidden(isEditing)
                .navigationTitle(title)
                .navigationBarTitleDisplayMode(.inline)
                // A NavigationLink inside the paged TabView cannot reach the stack: it pushes a blank screen.
                .navigationDestination(item: $jsonViewerRoute) { route in
                    JSONValueViewer(route: route)
                }
                .navigationDestination(item: $fullValueRoute) { route in
                    fullValue(route)
                }
                .toolbar {
                    ToolbarItemGroup(placement: .primaryAction) { actions }
                    if isEditing {
                        ToolbarItem(placement: .cancellationAction) { leading }
                    }
                }
                // This screen stays up over a lost session, so the state and Reconnect show here.
                .connectionStatusToolbar(for: coordinator)
        }
    }

    // As the bar's own buttons do, these stop growing where the bar would push the row away.
    private var header: some View {
        HStack(spacing: 20) {
            leading
            Text(title)
                .font(.headline)
                .lineLimit(1)
                .frame(maxWidth: .infinity)
                .accessibilityAddTraits(.isHeader)
            actions
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.borderless)
        .imageScale(.large)
        .padding(.horizontal, 20)
        .frame(minHeight: 44)
        .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
    }
}

private struct ValueSheet<Screen: View>: View {
    @Environment(\.dismiss) private var dismiss
    @ViewBuilder let screen: Screen

    var body: some View {
        NavigationStack {
            screen
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        CloseButton { dismiss() }
                    }
                }
        }
    }
}

private struct FullValueScreen: View {
    let title: String
    let text: String

    var body: some View {
        JSONTextView(readOnlyText: text)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .primaryAction) {
                    Button("Copy", systemImage: "doc.on.doc") {
                        ClipboardExporter.copyToClipboard(text)
                    }
                }
            }
    }
}
