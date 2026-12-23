//
//  FilterBarHosting.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProUIModels

@MainActor
internal protocol FilterBarActions: AnyObject {
    func applyCheckedFilters()
    func applyFiltersInCurrentMode()
    func applyFilterAlone(_ filterID: UUID)
    func turnOffFilters()
    func removeFilter(_ filterID: UUID)
    func clearFilters()
    func closeFilterPanel()
    func focusGrid()
    func openFilterSettings()
}

@MainActor
internal protocol FilterSQLPreviewing: AnyObject {
    var filterPreviewDatabaseType: DatabaseType { get }
    func filterPreviewSQL() -> String
}

@MainActor
internal protocol FilterPresetStoring: AnyObject {
    func loadAllPresets() -> [FilterPreset]
    func savePreset(_ preset: FilterPreset) throws
    func deletePreset(_ preset: FilterPreset) throws
}

extension FilterPresetStorage: FilterPresetStoring {}

// A key-value store's browse: the pattern and type the plugin's own filter reads.
@MainActor
internal protocol FilterBarPatternSearching: AnyObject {
    func applyBrowseSearch(_ search: BrowseSearchState)
    func clearBrowseSearchAndReload()
}

internal struct FilterBarPattern {
    let descriptor: BrowseFilterDescriptor
    let search: any FilterBarPatternSearching
}

internal struct FilterBarConfiguration {
    var columns: [String]
    var primaryKeyColumn: String?
    // Columns that hold text, which a new condition starts on contains for.
    var textColumns: Set<String> = []
    var enumValuesByColumn: [String: [String]] = [:]
    var fieldPaths: [PluginFieldPath] = []
    var valueCompletionKeywords: [String] = []
    var modes: FilterBarModes
    // "SQL" on a SQL engine, "Raw Filter" on a store whose own filter is not SQL.
    var rawModeLabel = String(localized: "SQL")
    // The keyword the clause follows, shown before the field; nil where the engine has none.
    var rawClauseKeyword: String?
    var rawSQLCompletionProvider: RawSQLFilterCompletionProvider?
    // The server's message when the clause last failed to run.
    var rawClauseError: String?
    var caseMatching: FilterCaseMatching
    var operators: [FilterOperator] = FilterOperator.allCases
    var offersMatchAny = true
    var offersAnyColumn = false
    var sqlPreview: (any FilterSQLPreviewing)?
    var presetStore: (any FilterPresetStoring)?
    var pattern: FilterBarPattern?
    // A new number puts the keyboard in the bar.
    var focusRequests = 0
}
