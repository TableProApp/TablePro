import SwiftUI
import TableProModels
import TableProSyncTransport

struct SettingsView: View {
    private static let privacyPolicyURL = URL(string: "https://tablepro.app/privacy")

    @Environment(AppState.self) private var appState

    @AppStorage(AppLockState.lockEnabledKey) private var lockEnabled = false
    @AppStorage(AppLockState.lockTimeoutKey) private var lockTimeoutSeconds = AppLockState.AutoLockTimeout.fiveMinutes.rawValue
    @AppStorage(AppPreferences.syncPasswordsKey) private var syncPasswords = false
    @AppStorage(AppPreferences.defaultPageSizeKey) private var defaultPageSize = 100
    @AppStorage(AppPreferences.defaultSafeModeKey) private var defaultSafeModeRaw: String?
    @AppStorage(AppPreferences.exactDefaultSafeModeKey) private var exactDefaultSafeModeRaw: String?
    @AppStorage(AppPreferences.hideQueryPreviewInActivityKey) private var hideQueryPreviewInActivity = false

    private let auth = BiometricAuthService()

    var body: some View {
        Form {
            AccountSection(account: appState.account, managed: appState.onboarding.managed)
            biometricSection
            iCloudSection
            connectionsSection
            dataSection
            usageDataSection
            liveActivitySection
            aboutSection
        }
        .navigationTitle(String(localized: "Settings"))
    }

    @ViewBuilder
    private var biometricSection: some View {
        let availability = auth.availability
        if availability != .unavailable {
            Section {
                Toggle(toggleLabel(for: availability), isOn: lockBinding)

                if lockEnabled {
                    Picker(String(localized: "Auto-Lock"), selection: $lockTimeoutSeconds) {
                        ForEach(AppLockState.AutoLockTimeout.allCases) { option in
                            Text(option.displayName).tag(option.rawValue)
                        }
                    }
                }
            } header: {
                Text("Security")
            } footer: {
                if lockEnabled {
                    Text("Locks TablePro when reopened after the selected idle time. Cold launches always require authentication.")
                }
            }
        }
    }

    private var iCloudSection: some View {
        Section {
            Toggle(String(localized: "iCloud Sync"), isOn: cloudSyncBinding)
                .disabled(appState.onboarding.managed.locksICloudSync)
            if appState.onboarding.isCloudSyncEnabled {
                LabeledContent(String(localized: "Last Sync")) {
                    lastSyncLabel
                }
                if let problem = appState.syncCoordinator.status.error {
                    syncProblemRows(SyncStatusPresentation(problem))
                }
                Toggle(String(localized: "Sync Passwords"), isOn: $syncPasswords)
            }
        } header: {
            Text("Sync")
        } footer: {
            if !appState.onboarding.managed.allowsICloudSync {
                Text("Your organization turned off iCloud sync for TablePro.")
            } else if appState.onboarding.managed.locksICloudSync {
                Text("Your organization manages iCloud sync for TablePro.")
            } else if appState.onboarding.isCloudSyncEnabled {
                Text("Passwords sync through iCloud Keychain, which is end-to-end encrypted. Turning it on affects new saves only, so re-save a password to sync it.")
            } else {
                Text("When off, nothing is sent to iCloud and nothing already there is deleted. Changes you make meanwhile sync once you turn it back on.")
            }
        }
    }

    /// Last Sync keeps the last run that finished, even while a problem stands below it: the date
    /// is how long this device has gone without syncing.
    @ViewBuilder
    private var lastSyncLabel: some View {
        switch appState.syncCoordinator.status {
        case .syncing:
            HStack(spacing: 6) {
                ProgressView().controlSize(.mini)
                Text(String(localized: "Syncing\u{2026}"))
                    .foregroundStyle(.secondary)
            }
        case .idle, .error, .disabled:
            if let date = appState.syncCoordinator.lastSyncDate {
                Text(date, style: .relative)
                    .foregroundStyle(.secondary)
            } else {
                Text(String(localized: "Never"))
                    .foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder
    private func syncProblemRows(_ presentation: SyncStatusPresentation) -> some View {
        Label {
            VStack(alignment: .leading, spacing: 4) {
                Text(presentation.title)
                Text(presentation.message)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                if let guidance = presentation.guidance {
                    Text(guidance)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
        } icon: {
            Image(systemName: presentation.symbolName)
                .foregroundStyle(.orange)
        }
        // The iCloud Sync toggle above is already the way to turn sync off.
        ForEach(presentation.mobileActions.filter { $0 != .turnOffSync }) { action in
            Button(action.title) {
                appState.performSyncAction(action)
            }
        }
    }

    // Section names follow the Mac's Settings panes where the setting lives there too.
    private var connectionsSection: some View {
        Section {
            SafeModeRow(title: "Default Safe Mode", level: defaultSafeModeBinding)
        } header: {
            Text("Connections")
        } footer: {
            Text("Applied when you add a connection.")
        }
    }

    private var dataSection: some View {
        Section {
            Picker(String(localized: "Rows per Page"), selection: $defaultPageSize) {
                ForEach(AppPreferences.pageSizeOptions, id: \.self) { size in
                    Text("\(size) rows").tag(size)
                }
            }
        } header: {
            Text("Data")
        } footer: {
            Text("Applied when a table opens for the first time.")
        }
    }

    private var usageDataSection: some View {
        Section {
            Toggle(String(localized: "Share Usage Data"), isOn: usageDataBinding)
                .disabled(!appState.onboarding.managed.allowsUsageData)
        } header: {
            Text("Privacy")
        } footer: {
            if !appState.onboarding.managed.allowsUsageData {
                Text("Your organization turned off usage data for TablePro.")
            } else {
                usageDataExplanation
            }
        }
    }

    private var usageDataExplanation: some View {
        Text("Off until you turn it on. Sent to PostHog with a random ID: app and iOS versions, device model, screen size, language, time zone, network type, database types, connection count, and first connection and query. PostHog derives an approximate location from your IP address. Never hostnames, credentials, queries, or rows.")
    }

    private var liveActivitySection: some View {
        Section {
            Toggle(String(localized: "Hide Query"), isOn: $hideQueryPreviewInActivity)
        } header: {
            Text("Live Activities")
        } footer: {
            Text("When on, the lock screen and Dynamic Island show \"Running query\" instead of the SQL preview.")
        }
    }

    private var aboutSection: some View {
        Section("About") {
            LabeledContent(String(localized: "Version"), value: versionText)
            if FeatureHighlights.release(appState.currentAppVersion) != nil {
                NavigationLink(String(localized: "What's New")) {
                    WhatsNewSettingsPage(version: appState.currentAppVersion)
                }
            }
            if let privacyPolicyURL = Self.privacyPolicyURL {
                Link(String(localized: "Privacy Policy"), destination: privacyPolicyURL)
            }
            NavigationLink(String(localized: "Acknowledgements")) {
                AcknowledgementsView()
            }
        }
    }

    private var versionText: String {
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? ""
        guard !build.isEmpty else { return appState.currentAppVersion }
        return String(format: String(localized: "%1$@ (%2$@)"), appState.currentAppVersion, build)
    }

    private var defaultSafeModeBinding: Binding<SafeModeLevel> {
        Binding(
            get: { AppPreferences.defaultSafeMode(stored: defaultSafeModeRaw, exact: exactDefaultSafeModeRaw) },
            set: { level in
                defaultSafeModeRaw = level.previousStableValue
                exactDefaultSafeModeRaw = level.rawValue
            }
        )
    }

    private var lockBinding: Binding<Bool> {
        Binding(
            get: { lockEnabled },
            set: { enabled in
                guard !enabled else {
                    lockEnabled = true
                    return
                }
                Task { await turnOffLock() }
            }
        )
    }

    private func turnOffLock() async {
        let reason = String(localized: "Authenticate to stop locking TablePro.")
        guard await auth.authenticate(reason: reason) else { return }
        lockEnabled = false
    }

    private var cloudSyncBinding: Binding<Bool> {
        Binding(
            get: { appState.onboarding.isCloudSyncEnabled },
            set: { appState.setCloudSyncEnabled($0) }
        )
    }

    private var usageDataBinding: Binding<Bool> {
        Binding(
            get: { appState.onboarding.isUsageDataEnabled },
            set: { appState.setUsageDataEnabled($0) }
        )
    }

    private func toggleLabel(for availability: BiometricAuthService.Availability) -> String {
        switch availability {
        case .faceID: String(localized: "Require Face ID")
        case .touchID: String(localized: "Require Touch ID")
        case .opticID: String(localized: "Require Optic ID")
        case .unavailable: ""
        }
    }
}
