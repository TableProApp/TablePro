import SwiftUI

internal struct AppearanceSettingsView: View {
    @Binding internal var settings: AppearanceSettings
    @Binding internal var appearanceMode: AppAppearanceMode
    @Binding internal var dockIcon: DockIcon
    @Binding internal var typography: TypographySettings

    internal var body: some View {
        SettingsFormPage(identifier: "settings-pane-appearance") {
            AppearanceChoicesView(settings: $settings, appearanceMode: $appearanceMode) {
                SettingsDrillRow(route: SettingsRoute.page(.manageThemes), title: SettingsPage.manageThemes.title)
                    .settingsRow(.drill(.manageThemes))
            }

            Section {
                DockIconPicker(selection: $dockIcon)
                    .settingsRow(.dockIcon)
            } header: {
                Text(verbatim: SettingsRow.dockIcon.title)
            } footer: {
                if let detail = SettingsRow.dockIcon.detail {
                    Text(verbatim: detail)
                }
            }

            Section("Fonts") {
                TypographyRow(domain: .editor, typography: $typography)
                TypographyRow(domain: .dataGrid, typography: $typography)
            }
        }
    }
}
