//
//  DataFileFilterBar.swift
//  TablePro
//

import SwiftUI
import TableProUIModels

struct DataFileFilterBar: View {
    @ObservedObject var controller: DataFileController

    var body: some View {
        FilterBar(
            state: $controller.filterState,
            configuration: FilterBarConfiguration(
                columns: controller.columnNames.displayNames,
                primaryKeyColumn: nil,
                // A data file's cells are the text read from it.
                textColumns: Set(controller.columnNames.displayNames),
                modes: FilterBarModes(offersRawClause: false, usesKeyPattern: false),
                caseMatching: .inMemory,
                offersAnyColumn: true,
                sqlPreview: nil,
                presetStore: FilterPresetStorage.shared
            ),
            actions: controller
        )
    }
}

extension DataFileController: FilterBarActions {
    func closeFilterPanel() {
        filterState.isVisible = false
        focusGrid()
    }

    func focusGrid() {
        gridModel.focus()
    }

    func openFilterSettings() {
        WindowOpener.shared.openSettings(SettingsLocation(page: .filters))
    }

    func addBlankFilter(columnName: String) {
        filterState.addFilter(forColumn: columnName, settings: FilterSettingsStorage.shared.settings, isTextColumn: true)
    }
}
