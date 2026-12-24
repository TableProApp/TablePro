import SwiftUI
import TableProDatabase
import TableProModels

struct InsertRowView: View {
    let table: TableInfo
    let columnDetails: [ColumnInfo]
    let session: ConnectionSession?
    let databaseType: DatabaseType
    let schema: String?
    let database: String?
    let safeModeLevel: () -> SafeModeLevel
    var onInserted: (() -> Void)?

    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(ConnectionCoordinator.self) private var coordinator

    // A column absent from this dictionary is left out of the `INSERT` so the database applies
    // its own default. Keying by name rather than by position is what keeps the state from
    // drifting when `columnDetails` arrives or changes while the sheet is open.
    @State private var fields: [String: PayloadValue] = [:]
    @State private var isSaving = false
    @State private var operationError: AppError?
    @State private var showOperationError = false
    @State private var showInsertConfirmation = false
    @State private var writeGate = ConfirmedWriteGate<PlannedRowWrite>()
    @State private var hapticSuccess = false
    @State private var hapticError = false
    @State private var jsonEditorColumn: IndexedRow<ColumnInfo>?

    private var columnNames: [String] { columnDetails.map(\.name) }
    private var hasChanges: Bool { !fields.isEmpty }

    private var canSave: Bool {
        guard let driver = session?.driver else { return false }
        return (try? insertWrite.batch(on: driver)) != nil
    }

    private var insertWrite: PlannedRowWrite {
        PlannedRowWrite.insert(
            table: table.name, schema: schema, database: database, type: databaseType, columns: columnDetails,
            values: fields.reduce(into: [:]) { values, field in
                values[field.key] = Self.written(field.value, in: columnDetails.first { $0.name == field.key })
            }
        )
    }

    // The word NULL in a field whose type cannot hold it inserts NULL, as the row editor saves it. Sent as text, MySQL
    // without strict mode stored 0 in a NOT NULL column; NULL is refused there with the server's own message.
    static func written(_ value: PayloadValue, in column: ColumnInfo?) -> PayloadValue {
        guard case .text(let text) = value, let column, column.readsAsNull(text) else { return value }
        return .null
    }

    static func confirmationTitle(table: String) -> String {
        String(format: String(localized: "Add a Row to “%@”?"), table)
    }

    var body: some View {
        NavigationStack {
            Form {
                ForEach(columnDetails, id: \.name) { column in
                    Section {
                        columnRow(column)
                    } header: {
                        header(for: column)
                    } footer: {
                        footer(for: column)
                    }
                }

                if session != nil, !canSave {
                    Section {
                        Text("Fill in at least one column. This database cannot insert a row made only of defaults.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .scrollDismissesKeyboard(.interactively)
            .interactiveDismissDisabled(isSaving || hasChanges)
            .holdsScene(withUnsavedChanges: isSaving || hasChanges)
            .formStyle(.grouped)
            .navigationTitle("Add Row")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    DiscardChangesCancelButton(hasChanges: hasChanges) { dismiss() }
                        .disabled(isSaving)
                }
                ToolbarItem(placement: .confirmationAction) {
                    ConfirmButton(title: "Save", isInProgress: isSaving) {
                        Task { await insertRow() }
                    }
                    .disabled(isSaving || !canSave)
                }
            }
            .connectionStatusToolbar(for: coordinator)
            .onChange(of: columnNames) { _, newNames in
                let known = Set(newNames)
                fields = fields.filter { known.contains($0.key) }
            }
            .sensoryFeedback(.success, trigger: hapticSuccess)
            .sensoryFeedback(.error, trigger: hapticError)
            .alert(operationError?.title ?? "Error", isPresented: $showOperationError) {
                Button("OK", role: .cancel) {}
            } message: {
                if let recovery = operationError?.recovery {
                    Text(verbatim: "\(operationError?.message ?? "") \(recovery)")
                } else {
                    Text(operationError?.message ?? "")
                }
            }
            .alert(Self.confirmationTitle(table: table.name), isPresented: $showInsertConfirmation) {
                Button(String(localized: "Add Row")) {
                    Task { await executePendingInsert() }
                }
                Button(String(localized: "Cancel"), role: .cancel) { writeGate.cancel() }
            }
            .sheet(item: $jsonEditorColumn) { field in
                jsonEditor(for: field.values)
            }
        }
    }

    // MARK: - Rows

    @ViewBuilder
    private func columnRow(_ column: ColumnInfo) -> some View {
        // At the largest text sizes the menu takes the width the value needs.
        let stacks = dynamicTypeSize.isAccessibilitySize
        let layout = stacks ? AnyLayout(VStackLayout(alignment: .leading)) : AnyLayout(HStackLayout())
        layout {
            if column.isGenerated {
                Text("Computed by the database")
                    .font(.body)
                    .foregroundStyle(.secondary)
                    .italic()
            } else if column.rejectsWrittenValues {
                Text("Assigned by the database")
                    .font(.body)
                    .foregroundStyle(.secondary)
                    .italic()
            } else {
                if fields[column.name] == .null {
                    Text("NULL")
                        .font(.body)
                        .foregroundStyle(.secondary)
                        .italic()
                } else if ColumnInfo.isJSONType(typeName: column.typeName) {
                    jsonPreview(for: column)
                } else {
                    LiteralTextField(
                        placeholder(for: column),
                        text: literalBinding(for: column),
                        keyboardType: keyboardType(for: column)
                    )
                    .accessibilityLabel(Text(verbatim: column.name))
                }

                if !stacks {
                    Spacer()
                }

                stateMenu(for: column)
            }
        }
        if ColumnInfo.isJSONType(typeName: column.typeName), !column.isGenerated, !column.rejectsWrittenValues {
            Button {
                guard let index = columnDetails.firstIndex(where: { $0.name == column.name }) else { return }
                jsonEditorColumn = IndexedRow(id: index, values: column)
            } label: {
                Label("Edit JSON", systemImage: "pencil")
            }
        }
    }

    @ViewBuilder
    private func jsonPreview(for column: ColumnInfo) -> some View {
        if case .text(let value) = fields[column.name], !value.isEmpty {
            JSONFieldPreview(text: value)
        } else {
            Text(placeholder(for: column))
                .font(.body)
                .foregroundStyle(Color(.placeholderText))
        }
    }

    private func jsonEditor(for column: ColumnInfo) -> some View {
        let literal = literalBinding(for: column)
        return JSONValueEditorSheet(title: column.name, text: literal.wrappedValue, onDone: { text in
            guard text != literal.wrappedValue else { return }
            literal.wrappedValue = text
        })
    }

    private func stateMenu(for column: ColumnInfo) -> some View {
        Menu {
            Button {
                fields[column.name] = nil
            } label: {
                stateLabel(String(localized: "Use Default"), isActive: fields[column.name] == nil)
            }
            if column.isNullable {
                Button {
                    fields[column.name] = .null
                } label: {
                    stateLabel(String(localized: "NULL"), isActive: fields[column.name] == .null)
                }
            }
            Button {
                fields[column.name] = .text("")
            } label: {
                stateLabel(String(localized: "Empty String"), isActive: fields[column.name] == .text(""))
            }
        } label: {
            Text(stateBadge(for: column))
                .touchTargetLabel()
        }
        .menuStyle(.button)
        .buttonStyle(.bordered)
        .accessibilityLabel(Text(String(format: String(localized: "Value for %@"), column.name)))
        // The label replaces the title, which is where the choice shows.
        .accessibilityValue(Text(verbatim: stateBadge(for: column)))
    }

    @ViewBuilder
    private func stateLabel(_ title: String, isActive: Bool) -> some View {
        if isActive {
            Label(title, systemImage: "checkmark")
        } else {
            Text(title)
        }
    }

    private func stateBadge(for column: ColumnInfo) -> String {
        switch fields[column.name] {
        case .none: return String(localized: "DEFAULT")
        case .some(.null): return String(localized: "NULL")
        case .some(.text): return String(localized: "VALUE")
        }
    }

    @ViewBuilder
    private func header(for column: ColumnInfo) -> some View {
        HStack(spacing: 6) {
            if column.isPrimaryKey {
                Image(systemName: "key.fill")
                    .font(.caption2)
                    .foregroundStyle(.orange)
            }
            Text(column.name)

            Group {
                if column.isAutoIncrement {
                    Text("auto-increment")
                } else if column.isPrimaryKey {
                    Text("primary key")
                }
            }
            .font(.caption2)
            .foregroundStyle(.secondary)

            Spacer()

            MetadataBadge(column.typeName)
        }
    }

    @ViewBuilder
    private func footer(for column: ColumnInfo) -> some View {
        if column.isGenerated {
            Text("This column is generated, so it is never written.")
                .font(.caption2)
        } else if column.rejectsWrittenValues {
            Text("The database assigns this column, so it is never written.")
                .font(.caption2)
        } else if let defaultValue = column.defaultValue {
            Text("Default: \(defaultValue)")
                .font(.caption2)
        }
    }

    // MARK: - Field State

    private func literalBinding(for column: ColumnInfo) -> Binding<String> {
        Binding<String>(
            get: {
                if case .text(let value) = fields[column.name] { return value }
                return ""
            },
            set: { newValue in
                fields[column.name] = newValue.isEmpty ? nil : .text(newValue)
            }
        )
    }

    private func placeholder(for column: ColumnInfo) -> String {
        if column.isAutoIncrement { return String(localized: "Auto") }
        if let defaultValue = column.defaultValue { return String(format: String(localized: "Default: %@"), defaultValue) }
        return String(localized: "Default")
    }

    // The decimal pad has no minus sign, so a negative number could not be typed.
    private func keyboardType(for column: ColumnInfo) -> UIKeyboardType {
        ColumnInfo.isNumericType(typeName: column.typeName) ? .numbersAndPunctuation : .default
    }

    // MARK: - Insert

    private func insertRow() async {
        guard canSave else { return }

        switch writeGate.submit(insertWrite, under: safeModeLevel()) {
        case .blocked:
            return
        case .awaitConfirmation:
            showInsertConfirmation = true
        case .run(let write):
            await executeInsert(write)
        }
    }

    private func executePendingInsert() async {
        guard let confirmed = writeGate.confirm(under: safeModeLevel()) else { return }
        let proof = await SafeModeProof().checkWrite(under: safeModeLevel)
        guard proof == .passed else {
            if let error = proof.error {
                operationError = error
                showOperationError = true
            }
            return
        }
        await executeInsert(confirmed)
    }

    private func executeInsert(_ write: PlannedRowWrite) async {
        isSaving = true
        defer { isSaving = false }

        do {
            _ = try await coordinator.track {
                // Built on the live session: a redial since the sheet opened replaced its driver, and a lost one fails with why.
                guard let batch = try write.batch(on: coordinator.writableSession.get().driver) else { return 0 }
                return try await batch.run()
            }
            hapticSuccess.toggle()
            onInserted?()
            dismiss()
        } catch let held as SessionHeldByImport {
            operationError = held.appError
            showOperationError = true
            hapticError.toggle()
        } catch let unavailable as AppError {
            operationError = unavailable
            showOperationError = true
            hapticError.toggle()
        } catch {
            let context = ErrorContext(operation: "insertRow", databaseType: databaseType)
            operationError = ErrorClassifier.classify(error, context: context)
            showOperationError = true
            hapticError.toggle()
        }
    }
}
