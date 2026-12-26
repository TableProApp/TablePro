import SwiftUI
import TableProConnectionLibrary

struct ConnectionsSettingsView: View {
    @Binding var settings: GeneralSettings
    private let listPreferences: ConnectionListPreferences
    private let recentConnections: RecentConnectionsStore

    init(
        settings: Binding<GeneralSettings>,
        listPreferences: ConnectionListPreferences = .shared,
        recentConnections: RecentConnectionsStore = .shared
    ) {
        _settings = settings
        self.listPreferences = listPreferences
        self.recentConnections = recentConnections
    }

    var body: some View {
        SettingsFormPage(identifier: "settings-pane-connections") {
            Section {
                Picker(selection: $settings.connectionHealthCheck) {
                    Text(ConnectionHealthCheck.automatic.title).tag(ConnectionHealthCheck.automatic)
                    Divider()
                    ForEach(ConnectionHealthCheck.fixedIntervals) { option in
                        Text(option.title).tag(option)
                    }
                    Divider()
                    Text(ConnectionHealthCheck.onDemand.title).tag(ConnectionHealthCheck.onDemand)
                } label: {
                    SettingsRowLabel(.healthCheck)
                }
                .accessibilityIdentifier("connection-health-check-picker")
                .settingsRow(.healthCheck)

                Picker(selection: $settings.queryTimeoutSeconds) {
                    ForEach(GeneralSettings.queryTimeoutChoices(including: settings.queryTimeoutSeconds), id: \.self) { seconds in
                        Text(verbatim: GeneralSettings.queryTimeoutTitle(seconds)).tag(seconds)
                    }
                    Divider()
                    Text("No limit").tag(0)
                } label: {
                    SettingsRowLabel(.connectionQueryTimeout)
                }
                .accessibilityIdentifier("query-timeout-picker")
                .settingsRow(.connectionQueryTimeout)
            }

            RecentConnectionsSection(listPreferences: listPreferences, recentConnections: recentConnections)

            ConnectionsPagesSection()
        }
    }
}

private struct RecentConnectionsSection: View {
    @ObservedObject var listPreferences: ConnectionListPreferences
    @ObservedObject var recentConnections: RecentConnectionsStore

    var body: some View {
        Section {
            Toggle(isOn: Binding(get: { listPreferences.showsRecent }, set: { listPreferences.setShowsRecent($0) })) {
                SettingsRowLabel(.showRecentConnections)
            }
            .accessibilityIdentifier("show-recent-connections-toggle")
            .settingsRow(.showRecentConnections)

            // Stays enabled while Recent is hidden: the history also drives the Last Connected sort.
            LabeledContent {
                Button(String(localized: "Clear Recent")) {
                    recentConnections.clear()
                }
                .disabled(recentConnections.ledger.isEmpty)
                .accessibilityLabel(Text("Clear Recent Connections"))
                .accessibilityIdentifier("clear-recent-connections-button")
            } label: {
                SettingsRowLabel(.connectionHistory)
            }
            .settingsRow(.connectionHistory)
        } header: {
            Text("Recent Connections")
        }
    }
}

private struct ConnectionsPagesSection: View {
    @EnvironmentObject private var profiles: ProfilesSettingsModel
    @EnvironmentObject private var linkedFolders: LinkedFoldersModel
    @EnvironmentObject private var trustedLinks: TrustedLinksModel

    var body: some View {
        Section {
            SettingsDrillRow(
                route: SettingsRoute.page(.credentialProfiles),
                title: SettingsPage.credentialProfiles.title,
                value: profiles.isLoaded ? SettingsFormat.count(profiles.credentialProfiles.count) : nil
            )
            .settingsRow(.drill(.credentialProfiles))
            SettingsDrillRow(
                route: SettingsRoute.page(.sshProfiles),
                title: SettingsPage.sshProfiles.title,
                value: profiles.isLoaded ? SettingsFormat.count(profiles.sshProfiles.count) : nil
            )
            .settingsRow(.drill(.sshProfiles))
        }

        Section {
            SettingsDrillRow(
                route: SettingsRoute.page(.linkedFolders),
                title: SettingsPage.linkedFolders.title,
                value: SettingsFormat.count(linkedFolders.folders.count)
            )
            .settingsRow(.drill(.linkedFolders))
            SettingsDrillRow(
                route: SettingsRoute.page(.trustedLinks),
                title: SettingsPage.trustedLinks.title,
                value: SettingsFormat.count(trustedLinks.entries.count)
            )
            .settingsRow(.drill(.trustedLinks))
        }
    }
}
