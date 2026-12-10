//
//  FilterSettingsPage.swift
//  TablePro
//

import SwiftUI

struct FilterSettingsPage: View {
    // The filter bar's ⋯ menu writes the column order too, so the page reads the store rather than a copy.
    @ObservedObject private var storage = FilterSettingsStorage.shared

    private var settings: Binding<FilterSettings> {
        Binding(get: { storage.settings }, set: { storage.saveSettings($0) })
    }

    var body: some View {
        SettingsFormPage(identifier: SettingsPage.filters.pageIdentifier) {
            Section {
                Picker(selection: settings.defaultColumn) {
                    ForEach(FilterDefaultColumn.allCases) { option in
                        Text(option.displayName).tag(option)
                    }
                } label: {
                    SettingsRowLabel(.filterDefaultColumn)
                }
                .settingsRow(.filterDefaultColumn)

                Picker(selection: settings.defaultOperator) {
                    ForEach(FilterDefaultOperator.allCases) { option in
                        Text(option.displayName).tag(option)
                    }
                } label: {
                    Text(verbatim: SettingsRow.filterDefaultOperator.title)
                    Text(storage.settings.defaultOperator.settingsFooter)
                }
                .settingsRow(.filterDefaultOperator)
            } header: {
                Text("New Rows")
            }

            Section {
                Picker(selection: settings.columnOrder) {
                    ForEach(FilterColumnOrder.allCases) { option in
                        Text(option.displayName).tag(option)
                    }
                } label: {
                    SettingsRowLabel(.filterColumnOrder)
                }
                .settingsRow(.filterColumnOrder)
            } header: {
                Text("Column Picker")
            }

            Section {
                Picker(selection: settings.restoreBehavior) {
                    ForEach(FilterRestoreBehavior.allCases) { option in
                        Text(option.displayName).tag(option)
                    }
                } label: {
                    Text(verbatim: SettingsRow.savedFilters.title)
                    Text(storage.settings.restoreBehavior.settingsFooter)
                }
                .settingsRow(.savedFilters)

                Toggle(isOn: settings.alwaysShowPanel) { SettingsRowLabel(.alwaysShowFilterBar) }
                    .settingsRow(.alwaysShowFilterBar)
            } header: {
                Text("Reopening a Table")
            }
        }
    }
}
