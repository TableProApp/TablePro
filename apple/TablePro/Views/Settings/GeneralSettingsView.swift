import SwiftUI

struct GeneralSettingsView: View {
    @ObservedObject var settings: SettingsSlice<GeneralSettings>
    @ObservedObject var tabs: SettingsSlice<TabSettings>
    let onResetAll: () -> Void
    @ObservedObject private var policy = ManagedPolicyCenter.shared

    @AppStorage(SidebarPersistenceKey.defaultLayout, store: AppStorageEnvironment.shared.defaults)
    private var defaultSidebarLayout: SidebarLayout = .fallback

    @State private var showResetConfirmation = false

    var body: some View {
        SettingsFormPage(identifier: "settings-pane-general") {
            Section {
                Picker(selection: $settings.value.language) {
                    ForEach(AppLanguage.allCases) { language in
                        Text(language.displayName).tag(language)
                    }
                } label: {
                    SettingsRowLabel(.language)
                }
                .accessibilityIdentifier("general-language-picker")
                .settingsRow(.language)

                if settings.value.language != LanguageLaunchState.language {
                    LabeledContent {
                        Button(String(localized: "Relaunch")) {
                            UpdateCenter.shared.relaunch()
                        }
                        .accessibilityIdentifier("language-relaunch-button")
                    } label: {
                        Text("Relaunch TablePro to finish switching languages.")
                    }
                }

                Picker(selection: $settings.value.startupBehavior) {
                    ForEach(StartupBehavior.allCases) { behavior in
                        Text(behavior.displayName).tag(behavior)
                    }
                } label: {
                    SettingsRowLabel(.startup)
                }
                .accessibilityIdentifier("general-startup-picker")
                .settingsRow(.startup)
            }

            Section {
                SoftwareUpdateDrillRow()
                SettingsDrillRow(route: SettingsRoute.page(.commandLineTool), title: SettingsPage.commandLineTool.title)
                    .settingsRow(.drill(.commandLineTool))
            }

            sidebarSection

            Section("Tabs") {
                Picker(selection: $tabs.value.tableClickAction) {
                    ForEach(TableClickAction.allCases) { action in
                        Text(action.displayName).tag(action)
                    }
                } label: {
                    SettingsRowLabel(.tableClick)
                }
                .accessibilityIdentifier("table-click-picker")
                .settingsRow(.tableClick)
            }

            Section {
                Toggle(isOn: shareUsageData) {
                    Text(verbatim: SettingsRow.shareUsageData.title)
                    if policy.snapshot.allowsUsageData, let detail = SettingsRow.shareUsageData.detail {
                        Text(verbatim: detail)
                    } else {
                        Text("Managed by your organization")
                            .accessibilityIdentifier("general-share-usage-managed")
                    }
                }
                .disabled(!policy.snapshot.allowsUsageData)
                .accessibilityIdentifier("general-share-usage-toggle")
                .settingsRow(.shareUsageData)
            } header: {
                Text("Privacy")
            }

            Section {
                LabeledContent {
                    Button(String(localized: "Reset…"), role: .destructive) {
                        showResetConfirmation = true
                    }
                    .accessibilityLabel(String(localized: "Reset All Settings…"))
                    .accessibilityIdentifier("general-reset-all-button")
                } label: {
                    SettingsRowLabel(.resetAll)
                }
                .settingsRow(.resetAll)
            }
        }
        .alert(String(localized: "Reset all settings?"), isPresented: $showResetConfirmation) {
            Button(String(localized: "Reset"), role: .destructive) { onResetAll() }
            Button(String(localized: "Cancel"), role: .cancel) {}
        } message: {
            Text(
                """
                Every section returns to its default values. AI providers and their API keys, Enable AI features, \
                Share usage data, linked folders, trusted links, connections and history are kept.
                """
            )
        }
    }

    // The object rows keep the set and order of the sidebar's View Options menu, so the two map one to one.
    private var sidebarSection: some View {
        Section("Sidebar") {
            Toggle(isOn: $settings.value.showWorkspaceRail) {
                SettingsRowLabel(.showConnections)
            }
            .accessibilityIdentifier("show-connections-toggle")
            .settingsRow(.showConnections)

            Toggle(isOn: showsAllDatabasesByDefault) {
                SettingsRowLabel(.sidebarLayout)
            }
            .accessibilityIdentifier("show-all-databases-toggle")
            .settingsRow(.sidebarLayout)

            Toggle(isOn: $settings.value.showObjectIcons) {
                SettingsRowLabel(.showObjectIcons)
            }
            .accessibilityIdentifier("show-object-icons-toggle")
            .settingsRow(.showObjectIcons)

            Toggle(isOn: $settings.value.showObjectComments) {
                SettingsRowLabel(.showObjectComments)
            }
            .accessibilityIdentifier("show-object-comments-toggle")
            .settingsRow(.showObjectComments)

            Toggle(isOn: $settings.value.showSystemContainers) {
                SettingsRowLabel(.showSystemContainers)
            }
            .accessibilityIdentifier("show-system-containers-toggle")
            .settingsRow(.showSystemContainers)

            Toggle(isOn: $settings.value.showPartitions) {
                SettingsRowLabel(.showPartitions)
            }
            .accessibilityIdentifier("show-partitions-toggle")
            .settingsRow(.showPartitions)

            Toggle(isOn: $settings.value.showRowCounts) {
                SettingsRowLabel(.showRowCounts)
            }
            .accessibilityIdentifier("show-row-counts-toggle")
            .settingsRow(.showRowCounts)

            Picker(selection: $settings.value.sidebarRowSize) {
                ForEach(SidebarRowSizePreference.allCases, id: \.self) { size in
                    Text(size.title).tag(size)
                }
            } label: {
                SettingsRowLabel(.sidebarRowSize)
            }
            .accessibilityIdentifier("sidebar-row-size-picker")
            .settingsRow(.sidebarRowSize)
        }
    }
}

extension GeneralSettingsView {
    private var showsAllDatabasesByDefault: Binding<Bool> {
        Binding(
            get: { defaultSidebarLayout == .tree },
            set: { defaultSidebarLayout = $0 ? .tree : .flat }
        )
    }

    // UsageDataAllowed=false shows the switch off and leaves the person's own choice as it was.
    private var shareUsageData: Binding<Bool> {
        guard policy.snapshot.allowsUsageData else { return .constant(false) }
        return $settings.value.shareAnalytics
    }
}

// Only this row re-renders when the update status changes.
private struct SoftwareUpdateDrillRow: View {
    @ObservedObject private var updates = UpdateCenter.shared

    var body: some View {
        SettingsDrillRow(
            route: SettingsRoute.page(.softwareUpdate),
            title: SettingsPage.softwareUpdate.title,
            value: updates.status.pendingTitle
        )
        .settingsRow(.drill(.softwareUpdate))
    }
}
