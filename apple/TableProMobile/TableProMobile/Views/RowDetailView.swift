import SwiftUI
import TableProDatabase
import TableProModels

struct RowDetailView: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(ScenePresenter.self) private var presenter: ScenePresenter?
    @State private var viewModel: RowDetailViewModel
    @State private var fkPreviewItem: FKPreviewItem?
    @State private var showShareSheet = false
    @State private var shareText = ""
    @State private var hapticSuccess = false
    @State private var hapticError = false
    @State private var hapticSelection = 0
    @State private var showSaveConfirmation = false
    @State private var jsonEditorField: IndexedRow<String>?
    @State private var jsonViewerRoute: JSONValueViewer.Route?
    @State private var fullValueRoute: FullValueRoute?
    // Passed in, not read from the environment: on iPhone the collapsed split view pushes this screen without the
    // objects set on the detail column's stack (scripts/probes/check-collapsed-split-environment.sh).
    private let coordinator: ConnectionCoordinator

    init(
        columns: [ColumnInfo],
        rows: [Row],
        initialIndex: Int,
        table: TableInfo? = nil,
        session: ConnectionSession? = nil,
        columnDetails: [ColumnInfo] = [],
        databaseType: DatabaseType = .sqlite,
        schema: String? = nil,
        database: String? = nil,
        safeModeLevel: @escaping () -> SafeModeLevel = { .off },
        foreignKeys: @escaping @autoclosure () -> [ForeignKeyInfo] = [],
        onSaved: (() -> Void)? = nil,
        loadFullValue: ((CellRef) async throws -> String?)? = nil,
        coordinator: ConnectionCoordinator
    ) {
        self.coordinator = coordinator
        _viewModel = State(wrappedValue: RowDetailViewModel(
            columns: columns,
            rows: rows,
            initialIndex: initialIndex,
            table: table,
            session: session,
            columnDetails: columnDetails,
            databaseType: databaseType,
            schema: schema,
            database: database,
            safeModeLevel: safeModeLevel,
            foreignKeys: foreignKeys(),
            onSaved: onSaved,
            loadFullValue: loadFullValue,
            liveSession: table == nil ? nil : { coordinator.writableSession }
        ))
    }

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
        }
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
        .transactionBar(for: coordinator)
        .leavesAfterRollBack(of: coordinator, isTableRow: viewModel.table != nil, isEditing: viewModel.isEditing)
        .navigationBarBackButtonHidden(viewModel.isEditing)
        .holdsScene(withUnsavedChanges: viewModel.hasUnsavedEdits)
        .navigationTitle(viewModel.table?.name ?? String(format: String(localized: "Row %d of %d"), viewModel.currentIndex + 1, viewModel.rows.count))
        .navigationBarTitleDisplayMode(.inline)
        .onAppear { presenter?.noteUse(of: .detail) }
        // A NavigationLink inside the paged TabView cannot reach the stack: it pushes a blank screen.
        .navigationDestination(item: $jsonViewerRoute) { route in
            JSONValueViewer(route: route)
        }
        .navigationDestination(item: $fullValueRoute) { route in
            FullValueScreen(
                title: viewModel.columns.indices.contains(route.column) ? viewModel.columns[route.column].name : "",
                text: viewModel.completeValue(forRow: route.row, at: route.column) ?? ""
            )
        }
        .toolbar { rowDetailToolbar }
        // This screen stays up over a lost session, so the state and Reconnect show here.
        .connectionStatusToolbar(for: coordinator)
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
        .sheet(isPresented: $showShareSheet) {
            ActivityViewController(items: [shareText])
        }
        .sheet(item: $jsonEditorField) { field in
            JSONValueEditorSheet(title: viewModel.columns[field.id].name, text: field.values, onDone: { text in
                guard text != field.values else { return }
                viewModel.setEditedValue(text, at: field.id)
            })
        }
        .environment(coordinator)
    }

    @ToolbarContentBuilder
    private var rowDetailToolbar: some ToolbarContent {
        ToolbarItem(placement: .topBarTrailing) {
            Menu {
                shareMenuContent
            } label: {
                Label("Share", systemImage: "square.and.arrow.up")
            }
        }

        if viewModel.canEdit, !viewModel.isEditing {
            ToolbarItem(placement: .primaryAction) {
                Button { viewModel.startEditing() } label: {
                    Label("Edit", systemImage: "pencil")
                }
            }
        }

        if viewModel.isEditing {
            ToolbarItem(placement: .cancellationAction) {
                DiscardChangesCancelButton(hasChanges: viewModel.hasUnsavedEdits) {
                    viewModel.cancelEditing()
                }
                .disabled(viewModel.isSaving)
            }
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
    private var shareMenuContent: some View {
        Section("Share") {
            ForEach(ExportFormat.offered(for: viewModel.databaseType)) { format in
                Button {
                    guard let text = viewModel.exportCurrentRow(as: format) else {
                        hapticError.toggle()
                        return
                    }
                    shareText = text
                    showShareSheet = true
                } label: {
                    Label(format.rawValue, systemImage: "square.and.arrow.up")
                }
            }
        }
        Section("Copy to Clipboard") {
            ForEach(ExportFormat.offered(for: viewModel.databaseType)) { format in
                Button {
                    guard let text = viewModel.exportCurrentRow(as: format) else {
                        hapticError.toggle()
                        return
                    }
                    ClipboardExporter.copyToClipboard(text)
                } label: {
                    Label(format.rawValue, systemImage: "doc.on.clipboard")
                }
            }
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
                                fkPreviewItem = FKPreviewItem(reference: reference)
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
                    HStack(spacing: 6) {
                        if isPK {
                            Image(systemName: "key.fill")
                                .font(.caption2)
                                .foregroundStyle(.orange)
                        }
                        Text(column.name)

                        if viewModel.isEditing && !takesEdits {
                            Text("read-only")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }

                        Spacer()

                        MetadataBadge(column.typeName)
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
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
                    Text("Load full value")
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
            jsonEditorField = IndexedRow(id: index, values: text ?? "")
        } label: {
            Label("Edit JSON", systemImage: "pencil")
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

    // Names the cell rather than carrying its text, so the route stays cheap to compare.
    private struct FullValueRoute: Hashable {
        let row: Int
        let column: Int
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
