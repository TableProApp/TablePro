//
//  TableFilterBar.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit
import TableProUIModels

internal struct TableFilterBar: View {
    @ObservedObject var coordinator: MainContentCoordinator
    /// The panel draws `coordinator.selectedTabFilterState`, which lives on `QueryTabManager.tabs`
    /// and not on the coordinator, so the store that publishes it has to be named here. Without it
    /// SwiftUI compares this view's own stored properties, finds them unchanged and skips `body`:
    /// the row `onAppear` adds reached the model and never reached the screen, so ⌘⇧F opened an
    /// empty bar with nothing to type into and the keystrokes went to the object list instead. That
    /// is what the two closures this view used to carry were hiding, because a closure is never
    /// equal to another one and forced a re-evaluation on every parent render. (#3026)
    @ObservedObject var tabManager: QueryTabManager
    let columns: [String]
    let primaryKeyColumn: String?
    let textColumns: Set<String>
    let databaseType: DatabaseType
    let enumValuesByColumn: [String: [String]]

    @State private var rawSQLCompletionProvider: RawSQLFilterCompletionProvider?
    @State private var fieldPaths: [PluginFieldPath] = []

    private static let sqlKeywords = [
        "AND", "OR", "NOT", "IN", "LIKE", "BETWEEN",
        "IS NULL", "IS NOT NULL", "EXISTS",
        "CASE", "WHEN", "THEN", "ELSE", "END"
    ]

    var body: some View {
        FilterBar(
            state: coordinator.filterCoordinator.selectedTabFilterStateBinding,
            configuration: configuration,
            actions: coordinator.filterCoordinator
        )
        .onAppear {
            refreshRawSQLCompletionProvider()
        }
        .onValueChange(of: columns) { _, _ in
            refreshRawSQLCompletionProvider()
        }
        .onValueChange(of: suggestionSource) { _, _ in
            refreshRawSQLCompletionProvider()
        }
        .task(id: suggestionSource) {
            await loadFieldPaths()
        }
    }

    /// What both kinds of suggestion are read from: the table and the tab's scope. The name alone
    /// stayed equal across two tabs on `users` in two databases, so the second kept the first one's
    /// field paths and completions.
    private struct SuggestionSource: Hashable {
        let tableName: String?
        let scope: DatabaseScope?
    }

    private var suggestionSource: SuggestionSource {
        SuggestionSource(tableName: coordinator.currentTableName, scope: coordinator.selectedTabScope)
    }

    private var configuration: FilterBarConfiguration {
        let descriptor = coordinator.browseFilterDescriptor
        return FilterBarConfiguration(
            columns: columns,
            primaryKeyColumn: primaryKeyColumn,
            textColumns: textColumns,
            enumValuesByColumn: enumValuesByColumn,
            fieldPaths: fieldPaths,
            valueCompletionKeywords: isSQLDialect ? Self.sqlKeywords : [],
            modes: FilterBarModes(
                offersRawClause: PluginManager.shared.supportsRawFilter(for: databaseType),
                usesKeyPattern: descriptor != nil
            ),
            rawModeLabel: isSQLDialect ? String(localized: "SQL") : String(localized: "Raw Filter"),
            rawClauseKeyword: isSQLDialect ? "WHERE" : nil,
            rawSQLCompletionProvider: rawSQLCompletionProvider,
            rawClauseError: rawClauseError,
            caseMatching: .engine(PluginManager.shared.caseSensitivityStyle(for: databaseType)),
            operators: FilterOperator.choices(offeringRegex: PluginManager.shared.supportsRegexFilters(for: databaseType)),
            offersMatchAny: PluginManager.shared.supportsMatchAnyFilters(for: databaseType),
            sqlPreview: coordinator.filterCoordinator,
            presetStore: FilterPresetStorage.shared,
            pattern: descriptor.map { FilterBarPattern(descriptor: $0, search: coordinator.filterCoordinator) },
            focusRequests: coordinator.filterFocusRequests
        )
    }

    private var isSQLDialect: Bool {
        PluginManager.shared.sqlDialect(for: databaseType) != nil
    }

    // The server's refusal of the clause that runs, shown under the field it came from.
    private var rawClauseError: String? {
        guard let tab = tabManager.selectedTab,
              let message = tab.execution.errorMessage, !message.isEmpty,
              let clause = tab.filterState.rawClause,
              tab.filterState.aloneFilterID == clause.id else { return nil }
        return message
    }

    /// A relational driver reports no field paths, so this settles to an empty list without a
    /// round trip. `SQLSchemaProvider` caches per collection and folds concurrent callers into
    /// one sample, so reopening the panel does not resample.
    private func loadFieldPaths() async {
        guard let tableName = coordinator.currentTableName, !tableName.isEmpty,
              let scope = coordinator.selectedTabScope else {
            fieldPaths = []
            return
        }
        let provider = SchemaProviderRegistry.shared.getOrCreate(for: scope)
        let paths = await provider.fieldPaths(for: tableName)
        guard !Task.isCancelled else { return }
        fieldPaths = paths
    }

    private func refreshRawSQLCompletionProvider() {
        guard isSQLDialect,
              let tableName = coordinator.currentTableName,
              let scope = coordinator.selectedTabScope
        else {
            rawSQLCompletionProvider = nil
            return
        }
        let schemaProvider = SchemaProviderRegistry.shared.getOrCreate(for: scope)
        rawSQLCompletionProvider = RawSQLFilterCompletionProvider(
            schemaProvider: schemaProvider,
            databaseType: databaseType,
            tableName: tableName,
            connectionId: scope.connectionId
        )
    }
}
