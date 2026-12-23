//
//  FilterBar.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit
import TableProUIModels

// The one bar that narrows a grid's rows: conditions, the engine's own clause, or a key pattern.
struct FilterBar: View {
    @Binding var state: TabFilterState
    let configuration: FilterBarConfiguration
    let actions: any FilterBarActions

    @ObservedObject private var filterSettings = FilterSettingsStorage.shared
    @State private var columnMenuCache = FilterColumnMenuCache()
    @State private var showSQLSheet = false
    @State private var generatedSQL = ""
    @State private var showSavePresetAlert = false
    @State private var newPresetName = ""
    @State private var presetError: String?
    @State private var focusedFilterId: UUID?
    @State private var filterRowsHeight: CGFloat = 0
    @State private var patternDraft = BrowseSearchState()

    // Seeded once: a connection switch re-adds the bar and fires onAppear again, and the field commits only on Return,
    // so a pattern typed and not yet run survives the switch. A change to the running search arrives through onChange.
    init(state: Binding<TabFilterState>, configuration: FilterBarConfiguration, actions: any FilterBarActions) {
        _state = state
        self.configuration = configuration
        self.actions = actions
        _patternDraft = State(initialValue: state.wrappedValue.browseSearch)
    }

    private let maxFilterListHeight: CGFloat = 200
    // One identity for the clause field, so focus finds it before the clause has a row.
    private static let rawClauseFieldID = UUID()

    private var mode: FilterBarMode {
        configuration.modes.resolving(state.mode)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            switch mode {
            case .pattern:
                patternBar
            case .raw:
                rawClauseBar
            case .conditions:
                conditionsHeader
                if !state.conditionRows.isEmpty {
                    filterList
                }
            }
        }
        .controlSize(.small)
        .paneBarBackground(Color(nsColor: .windowBackgroundColor))
        .focusSection()
        .onExitCommand(perform: cancelEdit)
        .onAppear { prepareForEditing() }
        .onChange(of: configuration.focusRequests) { _ in prepareForEditing(keepingMode: true) }
        .onChange(of: configuration.columns) { _ in
            guard state.isVisible else { return }
            prepareForEditing()
        }
        .onChange(of: state.filters.isEmpty) { isEmpty in
            guard isEmpty, state.isVisible else { return }
            prepareForEditing()
        }
        .onChange(of: state.browseSearch) { patternDraft = $0 }
        .sheet(isPresented: $showSQLSheet) {
            if let sqlPreview = configuration.sqlPreview {
                SQLPreviewSheet(sql: generatedSQL, databaseType: sqlPreview.filterPreviewDatabaseType)
            }
        }
        .alert(String(localized: "Save Filter"), isPresented: $showSavePresetAlert) {
            TextField(String(localized: "Filter Name"), text: $newPresetName)
                .autocorrectionDisabled(true)
            Button("Cancel", role: .cancel) {}
            Button("Save") {
                savePreset(named: newPresetName)
            }
        } message: {
            Text("Saved filters appear in this menu for every table.")
        }
        .errorAlert(Binding(
            get: { presetError.map { ErrorPresentation(title: String(localized: "Couldn't Save Filters"), message: $0) } },
            set: { if $0 == nil { presetError = nil } }
        ))
    }

    // MARK: - Conditions

    private var conditionsHeader: some View {
        HStack(spacing: FilterRowView.spacing) {
            if !state.conditionRows.isEmpty {
                // Holds the rows' drag handle column, so this checkbox sits over the rows' checkboxes.
                Color.clear
                    .frame(width: FilterRowDragHandle.gutterWidth, height: 1)
                    .accessibilityHidden(true)

                TristateCheckbox(
                    state: TristateCheckbox.State(allEnabled: state.allEnabledState),
                    action: toggleAllFiltersEnabled
                )
                .help(String(localized: "Check or uncheck all conditions"))
                .accessibilityLabel(String(localized: "Check or uncheck all conditions"))
            }

            matchSentence

            Spacer(minLength: FilterRowView.spacing)

            trailingControls
        }
        .padding(.horizontal, FilterRowView.horizontalInset)
        .padding(.vertical, 6)
    }

    @ViewBuilder
    private var matchSentence: some View {
        Text("Show rows where")
            .font(.subheadline)
            .fixedSize()

        if configuration.offersMatchAny {
            Picker(String(localized: "Match"), selection: matchBinding) {
                Text("all").tag(ConditionMatch.all)
                Text("any").tag(ConditionMatch.any)
            }
            .pickerStyle(.menu)
            .labelsHidden()
            .fixedSize()
            .disabled(state.conditionRows.count < 2)
            .accessibilityLabel(String(localized: "Match all or any conditions"))
            .help(String(localized: "Show rows that match all conditions, or any of them"))
        } else {
            Text("all")
                .font(.subheadline)
                .fixedSize()
        }

        Text("of the following are true")
            .font(.subheadline)
            .lineLimit(1)
            .layoutPriority(-1)
    }

    private var matchBinding: Binding<ConditionMatch> {
        Binding(
            get: { state.filterLogicMode.match },
            set: { state.filterLogicMode = FilterLogicMode($0) }
        )
    }

    private var filterRows: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(state.conditionRows) { filter in
                FilterRowView(
                    filter: filterBinding(for: filter),
                    columnMenu: columnMenu,
                    completions: completionItems,
                    caseMatching: configuration.caseMatching,
                    operators: configuration.operators,
                    enumValuesByColumn: configuration.enumValuesByColumn,
                    fieldPaths: configuration.fieldPaths,
                    columnOrder: filterSettings.settings.columnOrder,
                    offersAnyColumn: configuration.offersAnyColumn,
                    reservesElementScope: reservesElementScope,
                    isAppliedAlone: state.aloneFilterID == filter.id,
                    onAdd: {
                        focusedFilterId = addDefaultFilter(after: filter.id)
                    },
                    onDuplicate: { duplicateFilter(filter) },
                    onRemove: { removeFilter(filter) },
                    onApplyAlone: {
                        actions.applyFilterAlone(filter.id)
                        actions.focusGrid()
                    },
                    onApplyChecked: applyAndFocusGrid,
                    onSubmit: submit,
                    onCancel: cancelEdit,
                    isReorderEnabled: state.conditionRows.count > 1,
                    canMoveUp: state.canMoveFilter(filter.id, direction: .up),
                    canMoveDown: state.canMoveFilter(filter.id, direction: .down),
                    onMoveUp: { state.moveFilter(filter.id, direction: .up) },
                    onMoveDown: { state.moveFilter(filter.id, direction: .down) },
                    onDropFilter: { draggedID in
                        state.moveFilter(draggedID, onto: filter.id)
                    },
                    focusedFilterId: $focusedFilterId
                )
            }
        }
        .padding(.bottom, 4)
    }

    private var measuredFilterRows: some View {
        filterRows.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { filterRowsHeight = $0 }
    }

    @ViewBuilder
    private var filterList: some View {
        if filterRowsHeight > maxFilterListHeight {
            ScrollView {
                measuredFilterRows
            }
            .frame(height: maxFilterListHeight)
        } else {
            measuredFilterRows
        }
    }

    // MARK: - Clause

    private var rawClauseBar: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: FilterRowView.spacing) {
                if let keyword = configuration.rawClauseKeyword {
                    Text(verbatim: keyword)
                        .font(.subheadline.monospaced())
                        .foregroundStyle(.secondary)
                        .fixedSize()
                        .accessibilityHidden(true)
                }

                FilterValueTextField(
                    text: $state.rawClauseText,
                    focusedId: $focusedFilterId,
                    identity: Self.rawClauseFieldID,
                    placeholder: rawClausePlaceholder,
                    completionSource: rawClauseCompletionSource,
                    allowsMultiLine: true,
                    isMonospaced: true,
                    onSubmit: submit,
                    onCancel: cancelEdit
                )
                .frame(minWidth: FilterRowView.valueFieldMinimumWidth)
                .accessibilityLabel(rawClauseAccessibilityLabel)
                .help(rawClauseHelp)

                trailingControls
            }

            if let error = configuration.rawClauseError {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.subheadline)
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
                    .padding(.leading, rawClauseErrorInset)
                    .accessibilityIdentifier("filter-clause-error")
            }
        }
        .padding(.horizontal, FilterRowView.horizontalInset)
        .padding(.vertical, 6)
    }

    private var rawClausePlaceholder: String {
        configuration.rawClauseKeyword == nil
            ? String(localized: "Filter")
            : String(localized: "e.g. id = 1")
    }

    private var rawClauseAccessibilityLabel: String {
        configuration.rawClauseKeyword == nil
            ? configuration.rawModeLabel
            : String(localized: "WHERE clause")
    }

    private var rawClauseHelp: String {
        configuration.rawClauseKeyword == nil
            ? String(localized: "A filter in this database's own language")
            : String(localized: "A WHERE condition, e.g. status = 'active'. Sort by clicking a column header.")
    }

    // Lines the message up under the field, past the keyword.
    private var rawClauseErrorInset: CGFloat {
        guard let keyword = configuration.rawClauseKeyword else { return 0 }
        return FilterControlMetrics.textWidth(keyword) + FilterRowView.spacing
    }

    private var rawClauseCompletionSource: FilterCompletionSource {
        if let provider = configuration.rawSQLCompletionProvider {
            return .sqlTokens(provider)
        }
        return .staticValues(completionItems)
    }

    // MARK: - Pattern

    @ViewBuilder
    private var patternBar: some View {
        if let pattern = configuration.pattern {
            HStack(spacing: FilterRowView.spacing) {
                NativeSearchField(
                    text: $patternDraft.pattern,
                    placeholder: pattern.descriptor.usesGlob
                        ? String(localized: "Key pattern, e.g. user:*")
                        : String(localized: "Key pattern"),
                    controlSize: .small,
                    onSubmit: { pattern.search.applyBrowseSearch(patternDraft) },
                    accessibilityIdentifier: "filter-key-pattern"
                )
                .frame(maxWidth: 360)

                if !pattern.descriptor.typeScopes.isEmpty {
                    Picker(String(localized: "Type"), selection: $patternDraft.typeScope) {
                        Text("All Types").tag(String?.none)
                        ForEach(pattern.descriptor.typeScopes) { scope in
                            Text(scope.label).tag(String?.some(scope.id))
                        }
                    }
                    .labelsHidden()
                    .pickerStyle(.menu)
                    // Driver-supplied type names: unbounded, the widest would push the bar past the pane.
                    .frame(maxWidth: 160)
                    .onChange(of: patternDraft.typeScope) { scope in
                        guard scope != state.browseSearch.typeScope else { return }
                        pattern.search.applyBrowseSearch(patternDraft)
                    }
                }

                Spacer(minLength: FilterRowView.spacing)

                Button("Clear") {
                    patternDraft = BrowseSearchState()
                    pattern.search.clearBrowseSearchAndReload()
                }
                .secondaryActionStyle()
                .disabled(!patternDraft.isActive && !state.hasActiveBrowseSearch)

                Button("Apply") {
                    pattern.search.applyBrowseSearch(patternDraft)
                }
                .primaryActionStyle()
                .keyboardShortcut(.return, modifiers: .command)
                .disabled(patternDraft == state.browseSearch)
                .help(String(localized: "Show the keys that match (⌘↩)"))
            }
            .padding(.horizontal, FilterRowView.horizontalInset)
            .padding(.vertical, 6)
        }
    }

    // MARK: - Shared controls

    @ViewBuilder
    private var trailingControls: some View {
        if let statusText {
            Text(statusText)
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
                .accessibilityIdentifier("filter-status")
        }

        if configuration.modes.offersSwitch {
            Picker(String(localized: "Filter mode"), selection: modeBinding) {
                Text("Conditions").tag(FilterBarMode.conditions)
                Text(configuration.rawModeLabel).tag(FilterBarMode.raw)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .fixedSize()
            .accessibilityIdentifier("filter-mode")
            .help(String(localized: "Filter by conditions, or by a clause you write"))
        }

        optionsMenu

        Button("Clear", action: clear)
            .secondaryActionStyle()
            .disabled(!canClear)
            .help(String(localized: "Remove every condition and show all rows"))

        Button("Apply", action: applyAndFocusGrid)
            .primaryActionStyle()
            .keyboardShortcut(.return, modifiers: .command)
            .disabled(!state.canApplyCheckedRows)
            .help(String(localized: "Apply the filter (⌘↩)"))
    }

    private var statusText: String? {
        switch state.status {
        case .notApplied: String(localized: "Not applied")
        case .changesNotApplied: String(localized: "Changes not applied")
        // The clause always runs on its own, so only a condition row can be the one applied.
        case .appliedAlone: mode == .raw ? nil : String(localized: "Only one condition applied")
        case .applied, .empty: nil
        }
    }

    private var modeBinding: Binding<FilterBarMode> {
        Binding(
            get: { mode },
            set: { newMode in
                guard newMode != mode else { return }
                prepareForEditing(keepingMode: true) { $0.mode = newMode }
            }
        )
    }

    private var canClear: Bool {
        state.isFiltering || state.filters.contains { $0.isValid }
    }

    private var optionsMenu: some View {
        Menu {
            if let sqlPreview = configuration.sqlPreview {
                Button {
                    generatedSQL = sqlPreview.filterPreviewSQL()
                    showSQLSheet = true
                } label: {
                    Label(String(localized: "Preview Query"), systemImage: "text.magnifyingglass")
                }
                .disabled(state.checkedApplication == nil)

                Divider()
            }

            if let presetStore = configuration.presetStore {
                presetItems(presetStore)

                Divider()
            }

            Button(String(localized: "Turn Off Filter")) {
                actions.turnOffFilters()
                actions.focusGrid()
            }
            .disabled(!state.isFiltering)

            Divider()

            if mode == .conditions {
                Toggle(String(localized: "List Columns Alphabetically"), isOn: listsColumnsAlphabetically)
            }

            Button {
                actions.openFilterSettings()
            } label: {
                Label(String(localized: "Filter Settings…"), systemImage: "gearshape")
            }
        } label: {
            Image(systemName: "ellipsis.circle")
                .accessibilityLabel(String(localized: "Filter options"))
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .foregroundStyle(.secondary)
        .accessibilityIdentifier("filter-options")
        .help(String(localized: "Filter options"))
    }

    @ViewBuilder
    private func presetItems(_ presetStore: any FilterPresetStoring) -> some View {
        let presets = presetStore.loadAllPresets()
        if !presets.isEmpty {
            ForEach(presets) { preset in
                Button(action: { loadPreset(preset) }) {
                    HStack {
                        Text(preset.name)
                        if !presetColumnsMatch(preset) {
                            Spacer()
                            Image(systemName: "exclamationmark.triangle.fill")
                                .foregroundStyle(.yellow)
                                .help(String(localized: "Some columns in this filter don't exist in the current table"))
                                .accessibilityLabel(
                                    String(localized: "Some columns in this filter don't exist in the current table")
                                )
                        }
                    }
                }
            }
            Divider()
        }

        Button("Save Filter…") {
            newPresetName = ""
            showSavePresetAlert = true
        }
        .disabled(presetRows.isEmpty)

        if !presets.isEmpty {
            Menu("Delete Saved Filter") {
                ForEach(presets) { preset in
                    Button(preset.name, role: .destructive) {
                        writePresets { try presetStore.deletePreset(preset) }
                    }
                }
            }
        }
    }

    // MARK: - Helpers

    private var reservesElementScope: Bool {
        state.conditionRows.contains { filter in
            FilterColumnMenu.elementScope(for: filter.columnName, in: configuration.fieldPaths) != nil
        }
    }

    private var completionItems: [String] {
        configuration.columns + configuration.valueCompletionKeywords
    }

    private var columnMenu: FilterColumnMenu {
        columnMenuCache.menu(
            columns: configuration.columns,
            fieldPaths: configuration.fieldPaths,
            order: filterSettings.settings.columnOrder
        )
    }

    private var listsColumnsAlphabetically: Binding<Bool> {
        Binding(
            get: { filterSettings.settings.columnOrder == .alphabetical },
            set: { isOn in
                var settings = filterSettings.settings
                settings.columnOrder = isOn ? .alphabetical : .table
                filterSettings.saveSettings(settings)
            }
        )
    }

    private func filterBinding(for filter: TableFilter) -> Binding<TableFilter> {
        let stateBinding = $state
        let settings = filterSettings.settings
        let textColumns = configuration.textColumns
        return Binding(
            get: { stateBinding.wrappedValue.filters.first { $0.id == filter.id } ?? filter },
            set: { updated in
                let current = stateBinding.wrappedValue.filters.first { $0.id == filter.id } ?? filter
                stateBinding.wrappedValue.updateFilter(TabFilterState.followingColumnChange(
                    from: current, to: updated, settings: settings, textColumns: textColumns
                ))
            }
        )
    }

    // One write: the binding reads back what it held before a write in the same action, so a second write built on
    // that read undid the first, and a picked Conditions mode opened with no row to type in.
    private func prepareForEditing(keepingMode: Bool = false, after change: (inout TabFilterState) -> Void = { _ in }) {
        var next = state
        change(&next)
        guard configuration.modes.resolving(next.mode) != .pattern else {
            if next != state {
                state = next
            }
            return
        }
        next.prepareForEditing(
            settings: filterSettings.settings,
            modes: configuration.modes,
            columns: configuration.columns,
            primaryKeyColumn: configuration.primaryKeyColumn,
            textColumns: configuration.textColumns,
            keepingMode: keepingMode
        )
        if next != state {
            state = next
        }
        focusedFilterId = next.mode == .raw ? Self.rawClauseFieldID : next.conditionRows.last?.id
    }

    private func addDefaultFilter(after anchorID: UUID) -> UUID {
        state.addFilter(
            settings: filterSettings.settings,
            columns: configuration.columns,
            primaryKeyColumn: configuration.primaryKeyColumn,
            textColumns: configuration.textColumns,
            after: anchorID
        )
    }

    private func duplicateFilter(_ filter: TableFilter) {
        var next = state
        let copyID = next.duplicateFilter(filter)
        state = next
        focusedFilterId = copyID
    }

    private func toggleAllFiltersEnabled() {
        state.setAllFiltersEnabled(state.allEnabledState != true)
    }

    // The last condition closes the bar, so focus goes back to the grid with it.
    private func removeFilter(_ filter: TableFilter) {
        let removesLastRow = state.conditionRows.count == 1
        actions.removeFilter(filter.id)
        if removesLastRow {
            actions.focusGrid()
        }
    }

    private func applyAndFocusGrid() {
        actions.applyCheckedFilters()
        actions.focusGrid()
    }

    private func submit() {
        actions.applyFiltersInCurrentMode()
        actions.focusGrid()
    }

    private func clear() {
        actions.clearFilters()
    }

    // Escape first takes the draft back to what last ran; with nothing to take back it closes the bar.
    private func cancelEdit() {
        if mode == .pattern {
            if patternDraft != state.browseSearch {
                patternDraft = state.browseSearch
                return
            }
        } else if let reverted = state.revertingEdit() {
            state = reverted
            return
        }
        actions.closeFilterPanel()
        actions.focusGrid()
    }

    // Only what the current mode runs is saved, so a saved clause never rides along with conditions.
    private var presetRows: [TableFilter] {
        if mode == .raw {
            return state.rawClause.map { [$0] } ?? []
        }
        return state.conditionRows
    }

    private func loadPreset(_ preset: FilterPreset) {
        prepareForEditing {
            $0.loadPreset(preset, modes: configuration.modes, offersAnyColumn: configuration.offersAnyColumn)
        }
    }

    private func savePreset(named name: String) {
        guard !name.isEmpty, let presetStore = configuration.presetStore else { return }
        let preset = FilterPreset(name: name, filters: presetRows, logicMode: state.filterLogicMode)
        writePresets { try presetStore.savePreset(preset) }
    }

    private func writePresets(_ write: () throws -> Void) {
        do {
            try write()
        } catch {
            presetError = error.localizedDescription
        }
    }

    private func presetColumnsMatch(_ preset: FilterPreset) -> Bool {
        let knownPaths = Set(configuration.fieldPaths.map(\.path))
        return preset.filters.allSatisfy { filter in
            if filter.isRawSQL { return configuration.modes.available.contains(.raw) }
            if filter.matchesAnyColumn { return configuration.offersAnyColumn }
            return configuration.columns.contains(filter.columnName) || knownPaths.contains(filter.columnName)
        }
    }
}
