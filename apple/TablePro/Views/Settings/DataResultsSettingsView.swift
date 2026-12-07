import SwiftUI

struct DataResultsSettingsView: View {
    @ObservedObject var dataGrid: SettingsSlice<DataGridSettings>
    let valueColors: SettingsSlice<ValueColorSettings>
    let editor: SettingsSlice<EditorSettings>
    let history: SettingsSlice<HistorySettings>

    var body: some View {
        SettingsFormPage(identifier: "settings-pane-data") {
            DataGridSection(settings: $dataGrid.value, valueColors: valueColors, editor: editor)

            Section {
                SettingsDrillRow(route: SettingsRoute.page(.filters), title: SettingsPage.filters.title)
                    .settingsRow(.drill(.filters))
                // No value: Keep entries for also bounds query tab versions, so one word would mislead.
                SettingsDrillRow(route: SettingsRoute.page(.queryHistory), title: SettingsPage.queryHistory.title)
                    .settingsRow(.drill(.queryHistory))
                DataRewindDrillRow(history: history)
                    .settingsRow(.drill(.dataRewind))
            }
        }
    }
}
