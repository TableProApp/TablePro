import SwiftUI

internal struct AppearanceSettingsView: View {
    @Binding internal var settings: AppearanceSettings
    @Binding internal var appearanceMode: AppAppearanceMode
    @Binding internal var typography: TypographySettings

    internal var body: some View {
        SettingsFormPage(identifier: "settings-pane-appearance") {
            AppearanceChoicesView(settings: $settings, appearanceMode: $appearanceMode) {
                SettingsDrillRow(route: SettingsRoute.page(.manageThemes), title: SettingsPage.manageThemes.title)
                    .settingsRow(.drill(.manageThemes))
            }

            Section("Fonts") {
                TypographyRow(domain: .editor, typography: $typography)
                TypographyRow(domain: .dataGrid, typography: $typography)
            }
        }
    }
}
