import SwiftUI
import TableProCoreTypes
import TableProModels
import TableProPluginKit
import TableProQuery
import TableProSQLGrammar
import TableProUIModels

struct FilterSheetView: View {
    @Environment(\.dismiss) private var dismiss
    @Binding var filters: [TableFilter]
    @Binding var logicMode: FilterLogicMode
    let columns: [ColumnInfo]
    let databaseType: DatabaseType
    var operators: [FilterOperator] = FilterOperator.allCases
    // A clause of the person's own runs unchecked inside the browse read, so it is offered only where Safe Mode is off.
    var offersSQLClause = false
    let onApply: () -> Void
    let onClear: () -> Void

    @State private var sheet = FilterSheetDraft(filters: [], logicMode: .and, offersClause: false)
    @State private var showClearConfirmation = false

    private var isCaseSensitivityAdjustable: Bool {
        PluginSQLCaseFolding.isAdjustable(style: SQLBuilder.caseSensitivityStyle(for: databaseType))
    }

    // Found by id on every read: a field still on screen reads it once more after its condition was removed.
    private func conditionBinding(for filter: TableFilter) -> Binding<TableFilter> {
        Binding(
            get: { sheet.conditions.first { $0.id == filter.id } ?? filter },
            set: { sheet.update($0) }
        )
    }

    private func operatorSelection(_ filter: Binding<TableFilter>) -> Binding<FilterOperator> {
        Binding(
            get: { filter.wrappedValue.filterOperator },
            set: { filter.wrappedValue = filter.wrappedValue.selectingOperator($0) }
        )
    }

    private func row(for filter: TableFilter) -> ConditionRow {
        let arity: ConditionRow.OperatorArity = switch filter.filterOperator {
        case .isNull, .isNotNull: .none
        case .between: .pair
        default: .single
        }
        return ConditionRow(subject: .column(filter.columnName), arity: arity)
    }

    var body: some View {
        NavigationStack {
            Form {
                if sheet.modes.offersSwitch {
                    Section {
                        Picker("Filter Mode", selection: $sheet.mode) {
                            Text("Conditions").tag(FilterBarMode.conditions)
                            Text("SQL").tag(FilterBarMode.raw)
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                    }
                }

                switch sheet.mode {
                case .raw, .pattern:
                    clauseSection
                case .conditions:
                    conditionSections
                }

                if sheet.hasAnything || !filters.isEmpty {
                    Section {
                        Button("Clear…", role: .destructive) {
                            showClearConfirmation = true
                        }
                    } footer: {
                        Text("Removes every condition and shows all rows.")
                    }
                }
            }
            .navigationTitle("Filter")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    CancelButton { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Apply", action: apply)
                        .disabled(!sheet.canApply)
                        .keyboardShortcut(.return, modifiers: .command)
                }
            }
            .onAppear {
                sheet = FilterSheetDraft(filters: filters, logicMode: logicMode, offersClause: offersSQLClause, databaseType: databaseType)
            }
            .onChange(of: offersSQLClause) { _, offers in
                sheet.modes = FilterBarModes(offersRawClause: offers, usesKeyPattern: false)
            }
            .confirmationDialog(
                String(localized: "Clear Filter?"),
                isPresented: $showClearConfirmation,
                titleVisibility: .visible
            ) {
                Button(String(localized: "Clear"), role: .destructive) {
                    filters.removeAll()
                    logicMode = .and
                    onClear()
                    dismiss()
                }
            } message: {
                Text("All filter conditions will be removed.")
            }
        }
    }

    @ViewBuilder
    private var conditionSections: some View {
        if sheet.conditions.count > 1 {
            Section {
                Picker("Show Rows That Match", selection: $sheet.match) {
                    Text("All Conditions").tag(ConditionMatch.all)
                    Text("Any Condition").tag(ConditionMatch.any)
                }
            }
        }

        ForEach(sheet.conditions) { filter in
            let binding = conditionBinding(for: filter)
            Section {
                Toggle("Use This Condition", isOn: binding.isEnabled)
                conditionFields(filter: filter, binding: binding)
                    .disabled(!filter.isEnabled)
                Button("Remove Condition", role: .destructive) {
                    sheet.removeCondition(id: filter.id)
                }
            }
        }
        .onDelete { indexSet in
            sheet.conditions.remove(atOffsets: indexSet)
        }

        Section {
            Button {
                sheet.conditions.append(TableFilter(columnName: columns.first?.name ?? ""))
            } label: {
                Label("Add Condition", systemImage: "plus")
            }
            .disabled(columns.isEmpty)
        }
    }

    @ViewBuilder
    private func conditionFields(filter: TableFilter, binding: Binding<TableFilter>) -> some View {
        let shape = row(for: filter)
        Picker("Column", selection: binding.columnName) {
            ForEach(columns, id: \.name) { col in
                Text(col.name).tag(col.name)
            }
        }

        if shape.offersOperatorChoice {
            Picker("Operator", selection: operatorSelection(binding)) {
                ForEach(operators, id: \.self) { op in
                    Text(op.displayName).tag(op)
                }
            }
        }

        switch shape.operand {
        case .none, .clause:
            EmptyView()
        case .text, .choice:
            LiteralTextField("Value", text: binding.value)
        case .range:
            LiteralTextField("From", text: binding.value)
            LiteralTextField("To", text: binding.secondValue)
        }

        if filter.filterOperator.supportsCaseSensitivity, isCaseSensitivityAdjustable {
            Toggle("Match Case", isOn: binding.isCaseSensitive)
        }
    }

    private var clauseSection: some View {
        Section {
            LiteralTextField("e.g. id = 1", text: $sheet.clause)
        } header: {
            Text(verbatim: "WHERE")
        } footer: {
            if sheet.refusesClause {
                Text("A raw SQL filter must be one condition: no comment, no second statement, and every quote and parenthesis closed.")
            } else {
                Text("A WHERE condition in this database's SQL. It runs alone, without the conditions.")
            }
        }
    }

    private func apply() {
        let applied = sheet.applied
        filters = applied.filters
        logicMode = applied.logicMode
        onApply()
        dismiss()
    }
}

// What the sheet edits before Apply: the conditions and the clause are kept apart, so switching modes loses neither.
nonisolated struct FilterSheetDraft {
    var conditions: [TableFilter]
    var clause: String
    var match: ConditionMatch
    // Changes while the sheet is open when Safe Mode does, and a clause no longer offered then never applies.
    var modes: FilterBarModes
    private var chosenMode: FilterBarMode
    private let clauseReadings: [SQLLexicalGrammar]

    init(filters: [TableFilter], logicMode: FilterLogicMode, offersClause: Bool, databaseType: DatabaseType? = nil) {
        // T-SQL's rule that only one parenthesised group is one expression is left out, as in the Mac's filter.
        clauseReadings = SQLLexicalReadings.resolve(databaseTypeId: databaseType?.rawValue ?? "", declared: nil, session: nil)
            .all.map { $0.subtracting(.unterminatedStatements) }
        let raw = filters.first { $0.columnName == TableFilter.rawSQLColumn }
        modes = FilterBarModes(offersRawClause: offersClause, usesKeyPattern: false)
        conditions = filters.filter { $0.columnName != TableFilter.rawSQLColumn }
        clause = raw?.rawSQL ?? ""
        match = logicMode == .or ? .any : .all
        chosenMode = raw == nil ? .conditions : .raw
    }

    // A clause applied where the sheet no longer offers one opens on the conditions.
    var mode: FilterBarMode {
        get { modes.resolving(chosenMode) }
        set { chosenMode = newValue }
    }

    var canApply: Bool {
        switch mode {
        case .raw, .pattern:
            return !trimmedClause.isEmpty && !refusesClause
        case .conditions:
            // Every condition switched off is a filter kept for later, applied as no filter.
            return conditions.contains { $0.isEnabled && $0.isValid }
                || (!conditions.isEmpty && !conditions.contains(where: \.isEnabled))
        }
    }

    // A comment, a second statement or an open quote, read every way the engine may read the text.
    var refusesClause: Bool {
        !trimmedClause.isEmpty && !SQLExpressionFragment.isSingleExpression(trimmedClause, readings: clauseReadings)
    }

    mutating func update(_ condition: TableFilter) {
        guard let index = conditions.firstIndex(where: { $0.id == condition.id }) else { return }
        conditions[index] = condition
    }

    mutating func removeCondition(id: UUID) {
        conditions.removeAll { $0.id == id }
    }

    var hasAnything: Bool {
        !conditions.isEmpty || !clause.isEmpty
    }

    var applied: (filters: [TableFilter], logicMode: FilterLogicMode) {
        switch mode {
        case .raw, .pattern:
            return ([TableFilter(columnName: TableFilter.rawSQLColumn, rawSQL: trimmedClause)], .and)
        case .conditions:
            return (conditions, match == .any ? .or : .and)
        }
    }

    private var trimmedClause: String {
        clause.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

// MARK: - Filter Operator Display

extension FilterOperator {
    var displayName: String { title.text }

    var title: FilterOperatorTitle {
        switch self {
        case .equal: .equal
        case .notEqual: .notEqual
        case .greaterThan: .greaterThan
        case .greaterThanOrEqual: .greaterOrEqual
        case .lessThan: .lessThan
        case .lessThanOrEqual: .lessOrEqual
        case .like: .like
        case .notLike: .notLike
        case .isNull: .isNull
        case .isNotNull: .isNotNull
        case .in: .inList
        case .notIn: .notInList
        case .between: .between
        case .contains: .contains
        case .startsWith: .startsWith
        case .endsWith: .endsWith
        }
    }

    var needsValue: Bool {
        switch self {
        case .isNull, .isNotNull: return false
        default: return true
        }
    }
}
