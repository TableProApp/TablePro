import AppKit
import os
import SwiftUI
import TableProFFI
import TableProSyncTransport

// One pane for every provider: iCloud runs on the Apple Account, TablePro Sync on the TablePro account.
struct SyncSettingsView: View {
    @Binding var settings: SyncSettings

    @ObservedObject private var coordinator = SyncProviderCoordinator.shared
    @ObservedObject private var moves = ProviderMoves.shared
    @ObservedObject private var featureAccess = FeatureAccess.shared
    @ObservedObject private var policy = ManagedPolicyCenter.shared
    @ObservedObject private var approvals = SyncApprovalsModel.shared
    @ObservedObject private var conflicts = TeamLibrary.shared.conflicts

    @State private var sheet: SyncProviderSheet?
    @State private var asksICloudDeletion = false
    @State private var isDeletingICloudData = false
    @State private var iCloudDataProblem: String?
    @State private var serviceSyncProblem: String?

    private static let logger = Logger(subsystem: "com.TablePro", category: "SyncSettingsView")

    private var isSyncing: Bool {
        coordinator.syncStatus.isSyncing
    }

    private var layout: SyncPaneLayout {
        SyncPaneLayout(SyncPaneInputs(
            provider: settings.provider,
            choices: SyncProviderPolicy.choices(policy.snapshot),
            iCloudAccess: featureAccess.check(.iCloudSync),
            serviceAccess: featureAccess.check(.serviceSync),
            iCloudStatus: coordinator.syncStatus,
            engine: moves.engineStatus,
            serverLicense: featureAccess.state.serverLicense,
            // A Mac that never synced with iCloud has nothing of its own to delete there.
            offersICloudDataDeletion: coordinator.lastSyncDate != nil
                && ProviderMoves.offersICloudDataDeletion(settings.provider, under: policy.snapshot),
            scopes: moves.scopes,
            waitingApprovals: approvals.waiting,
            waitingConflicts: conflicts.conflicts.count,
            iCloudLastSynced: coordinator.lastSyncDate,
            unfinishedMoveBack: moves.unfinishedMoveBack,
            keys: moves.keyState,
            iCloudUnsynced: coordinator.engineUnsynced
        ))
    }

    var body: some View {
        let layout = self.layout
        let presentation = SyncStatusPresentation(status: coordinator.syncStatus)

        Form {
            if layout.asksNewIdentity {
                Section {
                    SyncNewIdentityNotice(moves: moves)
                }
            }

            if layout.showsUnfinishedMoveBack {
                Section {
                    SyncUnfinishedMoveBackNotice(moves: moves) {
                        sheet = moveToICloud
                    }
                }
            }

            if let notice = layout.iCloudNotice {
                Section {
                    noticeRow(notice)
                }
            }

            if let notice = layout.serviceNotice {
                Section {
                    SyncServiceNoticeRow(notice: notice) {
                        sheet = notice == .awaitsMoveBack ? moveToICloud : moveToService
                    }
                }
            }

            if Self.offersChoices(provider: settings.provider, layout: layout) {
                Section(String(localized: "Sync this Mac with")) {
                    ChoiceTiles(
                        label: String(localized: "Sync this Mac with"),
                        tiles: layout.options.map { option in
                            ChoiceTile(
                                value: option,
                                symbol: option.symbolName,
                                title: option.title,
                                detail: option.summary,
                                identifier: "settings-sync-choice-\(option.rawValue)"
                            )
                        },
                        selection: providerSelection
                    )
                    .disabled(sheet != nil)
                    .accessibilityIdentifier("settings-sync-provider")
                }
            }

            Section {
                if !Self.offersChoices(provider: settings.provider, layout: layout) {
                    providerPicker(layout)
                }

                if let gate = layout.licenseGate {
                    LicenseGateRow(feature: gate)
                }

                if layout.showsICloudStatus {
                    statusRow(presentation, layout: layout)
                }

                if let status = layout.serviceStatus {
                    serviceStatusRow(status, layout: layout, problem: serviceSyncProblem ?? layout.serviceProblem)
                }

                if !layout.keyActions.isEmpty {
                    keyActionsRow(layout)
                }

                if layout.showsWaitingRow {
                    waitingRow(layout)
                }

                ForEach(layout.serverPolicies, id: \.self) { serverPolicy in
                    NoticeLabel(serverPolicy.message, severity: serverPolicy == .personalSyncOff ? .warning : .info)
                        .accessibilityIdentifier("settings-sync-server-policy")
                }

                if layout.showsLastSynced {
                    lastSyncedRow(layout)
                }

                if layout.offersICloudDataDeletion {
                    iCloudDataRow
                }
            }

            if layout.showsCategories {
                categoriesSection(layout)
            }
        }
        .formStyle(.grouped)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-pane-sync")
        .task {
            // The engine's status names the provider it is on, which the TablePro Sync rows read.
            if settings.provider == .tableproSync, moves.engineStatus == nil {
                await moves.openEngine()
            }
        }
        .sheet(item: $sheet) { sheet in
            switch sheet {
            case .moveToService(let fromICloud, let session):
                SyncMoveSheet(moves: moves, fromICloud: fromICloud, session: session)
            case .moveToICloud(let session):
                SyncMoveBackSheet(moves: moves, session: session)
            case .reviewApprovals:
                SyncApprovalReviewSheet(model: approvals)
            case .resolveConflicts:
                TeamLibraryFieldConflictSheet(model: conflicts)
            case .approveThisMac(let request):
                AccountDeviceApprovalSheet(openRequest: request) { _ in
                    self.sheet = nil
                }
            case .useRecoveryKey:
                AccountRecoverEntrySheet {
                    self.sheet = nil
                }
            case .setUpRecoveryKey:
                AccountRecoveryKeySetupSheet { result in
                    self.sheet = result == .approvalNeeded ? .approveThisMac(request: nil) : nil
                }
            }
        }
        .messageAlert(isPresented: $asksICloudDeletion) {
            .command(
                String(localized: "Delete TablePro's Data from iCloud?"),
                message: String(
                    localized: "Devices still syncing with iCloud stop syncing until one of them uploads again. What this Mac and TablePro Sync hold stays."
                ),
                verb: String(localized: "Delete")
            ) {
                Task { await deleteICloudData() }
            }
        }
    }

    // MARK: - Provider

    // Off, the three ways are laid out with what each does (design.md: a few choices are large toggle buttons); once a
    // provider is chosen, the pane is about its status and the choice folds into one pop-up.
    static func offersChoices(provider: SyncProviderSetting, layout: SyncPaneLayout) -> Bool {
        provider == .off && !layout.isPickerLocked && layout.options.count > 1
    }

    private func providerPicker(_ layout: SyncPaneLayout) -> some View {
        Picker(selection: providerSelection) {
            ForEach(layout.options, id: \.self) { option in
                Text(option.title).tag(option)
            }
        } label: {
            Text("Sync this Mac with")
            if layout.managedNote != nil {
                Text("Managed by your organization")
                    .accessibilityIdentifier("settings-sync-managed")
            } else {
                Text(settings.provider.summary)
            }
        }
        .pickerStyle(.menu)
        .disabled(layout.isPickerLocked || sheet != nil)
        .accessibilityIdentifier("settings-sync-provider")
    }

    // Read when the sheet opens, since the move itself changes the stored provider.
    private var movesFromICloud: Bool {
        settings.provider == .iCloud
    }

    // The picker shows the stored provider; a move changes it only once the sheet confirms.
    private var providerSelection: Binding<SyncProviderSetting> {
        Binding(
            get: { settings.provider },
            set: { choose($0) }
        )
    }

    private func choose(_ next: SyncProviderSetting) {
        let current = settings.provider
        guard next != current else { return }
        switch next {
        case .off:
            Task { await moves.turnOff() }
        case .iCloud:
            guard featureAccess.isAvailable(.iCloudSync) else {
                LicenseGateAlert.present(for: .iCloudSync, in: NSApp.keyWindow)
                return
            }
            if current == .tableproSync {
                sheet = moveToICloud
            } else {
                settings.provider = .iCloud
            }
        case .tableproSync:
            guard featureAccess.isAvailable(.serviceSync) else {
                // After the account's own sign-in replaces a license key's, the move the person chose opens.
                LicenseGateAlert.present(for: .serviceSync, in: NSApp.keyWindow) {
                    guard featureAccess.isAvailable(.serviceSync), sheet == nil else { return }
                    sheet = moveToService
                }
                return
            }
            sheet = moveToService
        }
    }

    // Each move is bound to the sign-in it opens under: the plan the person confirms is that account's.
    private var moveToService: SyncProviderSheet {
        .moveToService(fromICloud: movesFromICloud, session: featureAccess.state.sessionID)
    }

    private var moveToICloud: SyncProviderSheet {
        .moveToICloud(session: featureAccess.state.sessionID)
    }

    // MARK: - Rows

    private func noticeRow(_ notice: SyncNotice) -> some View {
        SyncNoticeRow(symbolName: notice.symbolName, title: notice.title, message: notice.message) {
            ForEach(notice.actions) { action in
                control(for: action)
            }
        }
    }

    @ViewBuilder
    private func control(for action: SyncStatusAction) -> some View {
        switch action {
        case .tryAgain:
            Button(action.title) {
                Task { await coordinator.syncNow() }
            }
            .disabled(isSyncing)
        case .manageStorage:
            Button(action.title) {
                Self.openSystemSettings("x-apple.systempreferences:com.apple.systempreferences.AppleIDSettings*AppleIDSettings?iCloud")
            }
        case .openAccountSettings:
            Button(action.title) {
                Self.openSystemSettings("x-apple.systempreferences:com.apple.systempreferences.AppleIDSettings")
            }
        case .checkForUpdates:
            SyncUpdateActionButton()
        case .uploadAgain:
            Button(action.title) {
                Task { await coordinator.uploadAgain() }
            }
        case .turnOffSync:
            // The setting's commit also turns password sync off and stops the coordinator.
            Button(action.title) {
                settings.provider = .off
            }
        }
    }

    private func statusRow(_ presentation: SyncStatusPresentation, layout: SyncPaneLayout) -> some View {
        let waiting = layout.waitsInStatus ? layout.waitingTitle : nil
        let notSynced = waiting == nil && layout.iCloudNotSynced
        return SyncStatusRow(
            title: waiting ?? (notSynced ? SyncServiceStatus.notSynced.title : presentation.title),
            symbolName: waiting == nil && !notSynced ? presentation.symbolName : Self.waitingSymbol,
            isWarning: waiting != nil || notSynced || presentation.isWarning,
            isBusy: isSyncing,
            detail: presentation.statusDetail ?? layout.statusDetail,
            review: reviewAction(layout),
            resolve: resolveAction(layout),
            hasAccessory: layout.offersUpdateCheck
        ) {
            statusActions(layout)
        }
    }

    private func serviceStatusRow(_ status: SyncServiceStatus, layout: SyncPaneLayout, problem: String?) -> some View {
        let waiting = layout.waitsInStatus ? layout.waitingTitle : nil
        let detail = [status.detail, layout.statusDetail].compactMap(\.self).joined(separator: "\n")
        return SyncStatusRow(
            title: waiting ?? status.title,
            symbolName: waiting == nil ? status.symbolName : Self.waitingSymbol,
            isWarning: waiting != nil || status.isWarning,
            isBusy: status == .syncing || status == .connecting,
            detail: problem ?? (detail.isEmpty ? nil : detail),
            review: reviewAction(layout),
            resolve: resolveAction(layout),
            hasAccessory: layout.offersUpdateCheck
        ) {
            statusActions(layout)
        }
    }

    @ViewBuilder
    private func statusActions(_ layout: SyncPaneLayout) -> some View {
        if layout.offersUpdateCheck {
            SyncUpdateActionButton()
        }
    }

    // A row of its own, so the status keeps its title beside the label in the pane's width.
    private func keyActionsRow(_ layout: SyncPaneLayout) -> some View {
        HStack(spacing: 8) {
            Spacer(minLength: 0)
            keyActions(layout)
        }
    }

    @ViewBuilder
    private func keyActions(_ layout: SyncPaneLayout) -> some View {
        ForEach(layout.keyActions, id: \.self) { action in
            switch action {
            case .useRecoveryKey:
                Button(String(localized: "Use Recovery Key…")) {
                    sheet = .useRecoveryKey
                }
                .accessibilityHint(Text("Approves this Mac with your recovery key"))
                .accessibilityIdentifier("settings-sync-use-recovery-key")
            case .setUpRecoveryKey:
                Button(String(localized: "Set Up Recovery Key…")) {
                    sheet = .setUpRecoveryKey
                }
                .accessibilityIdentifier("settings-sync-set-up-recovery-key")
            case .approveThisMac(let request):
                Button(String(localized: "Approve This Mac…")) {
                    sheet = .approveThisMac(request: request)
                }
                .accessibilityHint(Text("Asks one of your other devices to approve this Mac"))
                .accessibilityIdentifier("settings-sync-approve-this-mac")
            }
        }
    }

    // Sync is off, or its state is stated in a notice above, and pulled changes or conflicts still wait: Team
    // Library's go on.
    private func waitingRow(_ layout: SyncPaneLayout) -> some View {
        SyncStatusRow(
            title: layout.waitingTitle ?? "",
            symbolName: Self.waitingSymbol,
            isWarning: true,
            isBusy: false,
            detail: layout.waitingDetail,
            review: reviewAction(layout),
            resolve: resolveAction(layout)
        )
    }

    private static let waitingSymbol = "exclamationmark.circle"

    private func reviewAction(_ layout: SyncPaneLayout) -> (() -> Void)? {
        layout.offersReview ? { sheet = .reviewApprovals } : nil
    }

    // The sheet opens from here or the Team Library header, never on its own after a pass (as Review's sheet).
    private func resolveAction(_ layout: SyncPaneLayout) -> (() -> Void)? {
        layout.offersResolve ? { sheet = .resolveConflicts } : nil
    }

    private func lastSyncedRow(_ layout: SyncPaneLayout) -> some View {
        LabeledContent {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                SyncLastSyncedText(date: layout.lastSynced)

                if layout.offersSyncNow {
                    Button("Sync Now") {
                        Task { await syncNow() }
                    }
                    .disabled(isSyncing)
                    .accessibilityIdentifier("settings-sync-now")
                }
            }
        } label: {
            Text("Last synced")
        }
    }

    private var iCloudDataRow: some View {
        LabeledContent {
            Button(String(localized: "Delete iCloud Data…"), role: .destructive) {
                iCloudDataProblem = nil
                asksICloudDeletion = true
            }
            .disabled(isDeletingICloudData)
            .accessibilityIdentifier("settings-sync-delete-icloud-data")
        } label: {
            Text("iCloud data")
            if let iCloudDataProblem {
                Text(iCloudDataProblem)
            } else {
                Text("TablePro's data stays in iCloud after this Mac stops syncing with it.")
            }
        }
    }

    private func categoriesSection(_ layout: SyncPaneLayout) -> some View {
        Section("What Syncs") {
            Toggle(isOn: syncConnections) {
                Text("Connections")
                Text("Connections set to Local only are left out.")
            }
            .accessibilityIdentifier("settings-sync-category-connections")

            Toggle(isOn: passwords(layout)) {
                Text("Passwords")
                Text(passwordsDetail(layout))
            }
            .disabled(!settings.syncConnections || layout.passwordsOffOnServer)
            .accessibilityIdentifier("settings-sync-category-passwords")

            Toggle("Groups & Tags", isOn: $settings.syncGroupsAndTags)
                .accessibilityIdentifier("settings-sync-category-groups-and-tags")

            Toggle("SSH Profiles", isOn: $settings.syncSSHProfiles)
                .accessibilityIdentifier("settings-sync-category-ssh-profiles")

            Toggle("Credential Profiles", isOn: $settings.syncCredentialProfiles)
                .accessibilityIdentifier("settings-sync-category-credential-profiles")

            Toggle("Saved Queries", isOn: $settings.syncSQLFavorites)
                .accessibilityIdentifier("settings-sync-category-saved-queries")

            Toggle("Table Favorites", isOn: $settings.syncTableFavorites)
                .accessibilityIdentifier("settings-sync-category-table-favorites")

            Toggle("Table Folders", isOn: $settings.syncTableFolders)
                .accessibilityIdentifier("settings-sync-category-table-folders")

            Toggle("Database Favorites", isOn: $settings.syncDatabaseFavorites)
                .accessibilityIdentifier("settings-sync-category-database-favorites")

            // Generic on purpose: the list of settings that stay on this Mac keeps growing.
            Toggle(isOn: $settings.syncSettings) {
                Text("Settings")
                Text(
                    "Preferences and custom themes. Some settings, such as fonts and the appearance mode, stay on this Mac."
                )
            }
            .accessibilityIdentifier("settings-sync-category-settings")

            if layout.showsHistory {
                LabeledContent {
                    EmptyView()
                } label: {
                    Text("Query History")
                    Text(
                        "End-to-end encrypted. A run stays on this Mac when its connection is Local only, it may hold a password, or its database is one TablePro can't check."
                    )
                }
                .accessibilityIdentifier("settings-sync-category-history")
            }
        }
    }

    private func passwordsDetail(_ layout: SyncPaneLayout) -> String {
        if layout.passwordsOffOnServer {
            return String(localized: "Your server does not sync passwords. Each one stays on this Mac.")
        }
        if settings.provider == .tableproSync {
            return String(
                localized: "End-to-end encrypted with your account's keys. This Mac also keeps its own copy of each password."
            )
        }
        return String(
            localized: "Stored in iCloud Keychain, end-to-end encrypted. Applies to each password the next time you save it."
        )
    }

    // iCloud Keychain and TablePro Sync each keep their own switch.
    private func passwords(_ layout: SyncPaneLayout) -> Binding<Bool> {
        let settings = $settings
        return Binding(
            get: { layout.passwordSwitch(settings.wrappedValue) },
            set: { settings.wrappedValue = settings.wrappedValue.settingPasswords($0, on: settings.wrappedValue.provider) }
        )
    }

    private var syncConnections: Binding<Bool> {
        let settings = $settings
        return Binding(
            get: { settings.wrappedValue.syncConnections },
            set: { settings.wrappedValue = settings.wrappedValue.settingConnections($0) }
        )
    }

    // MARK: - Actions

    private func syncNow() async {
        guard settings.provider == .tableproSync else {
            await coordinator.syncNow()
            return
        }
        serviceSyncProblem = nil
        do {
            try await moves.syncNow()
        } catch {
            Self.logger.error("Sync Now failed: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            serviceSyncProblem = ProviderMoves.message(for: error)
        }
    }

    private func deleteICloudData() async {
        isDeletingICloudData = true
        defer { isDeletingICloudData = false }
        do {
            try await moves.deleteICloudData()
        } catch {
            Self.logger.error("Deleting the iCloud data failed: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            iCloudDataProblem = String(localized: "TablePro's data could not be deleted from iCloud. Try again later.")
        }
    }

    // Notes and Freeform open these Apple Account panes, but the addresses are not documented.
    private static func openSystemSettings(_ address: String) {
        if let url = URL(string: address), NSWorkspace.shared.open(url) {
            return
        }
        logger.notice("System Settings did not open the Apple Account pane; opening System Settings instead")
        guard let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.systempreferences") else {
            logger.error("System Settings is not installed")
            return
        }
        NSWorkspace.shared.openApplication(at: app, configuration: NSWorkspace.OpenConfiguration())
    }
}

enum SyncProviderSheet: Hashable, Identifiable {
    case moveToService(fromICloud: Bool, session: String?)
    case moveToICloud(session: String?)
    case reviewApprovals
    case resolveConflicts
    case approveThisMac(request: String?)
    case useRecoveryKey
    case setUpRecoveryKey

    var id: Self { self }
}

extension SyncProviderSetting {
    var symbolName: String {
        switch self {
        case .off: "laptopcomputer"
        case .iCloud: "icloud"
        case .tableproSync: "arrow.triangle.2.circlepath"
        }
    }

    var title: String {
        switch self {
        case .off: String(localized: "Off")
        case .iCloud: "iCloud"
        case .tableproSync: "TablePro Sync"
        }
    }

    var summary: String {
        switch self {
        case .off:
            String(localized: "Connections and settings stay on this Mac.")
        case .iCloud:
            String(localized: "Keep your connections and the items you choose the same on devices signed in to your Apple Account.")
        case .tableproSync:
            String(localized: "Sync through your TablePro account with every device signed in to it, end-to-end encrypted.")
        }
    }
}

extension SyncServerPolicy {
    var message: String {
        switch self {
        case .personalSyncOff:
            String(localized: "Your server does not keep personal data, so this Mac keeps its own. Team Library goes on syncing.")
        case .passwordsOff:
            String(localized: "Your server does not sync passwords. Each one stays on this Mac.")
        case .historyOff:
            String(localized: "Your server does not sync query history. It stays on this Mac.")
        }
    }
}

extension SyncServiceStatus {
    var title: String {
        switch self {
        case .connecting: String(localized: "Connecting…")
        case .upToDate: String(localized: "Up to Date")
        case .notSynced: String(localized: "Some Changes Not Synced")
        case .syncing: String(localized: "Syncing…")
        case .waiting: String(localized: "Waiting to Retry")
        case .downloadOnly: String(localized: "Downloading Only")
        case .off: String(localized: "Sync Off")
        case .unavailable: String(localized: "Sync Is Unavailable")
        case .needsApproval: String(localized: "Waiting for Approval")
        case .locked(.deviceRemoved): String(localized: "Removed from Your Account")
        case .locked(.accountEnded): String(localized: "Keys Couldn't Be Restored")
        case .locked(.updateNeeded): String(localized: "Update Needed")
        case .locked: String(localized: "Needs Approval Again")
        case .needsRecoveryKey: String(localized: "Recovery Key Needed")
        }
    }

    var detail: String? {
        switch self {
        case .needsApproval:
            String(localized: "Approve this Mac from another device signed in to your account, or use your recovery key.")
        case .locked(let cause):
            AccountKeysText.lockMessage(cause)
        case .needsRecoveryKey:
            String(localized: "Set up a recovery key for your account before this Mac syncs.")
        case .connecting, .upToDate, .notSynced, .syncing, .waiting, .downloadOnly, .off, .unavailable:
            nil
        }
    }

    // Every symbol here ships with macOS 13.
    var symbolName: String {
        switch self {
        case .connecting: "ellipsis.circle"
        case .upToDate: "checkmark.circle"
        case .syncing: "arrow.triangle.2.circlepath"
        case .waiting: "clock"
        case .downloadOnly: "arrow.down.circle"
        case .off: "slash.circle"
        case .unavailable, .notSynced: "exclamationmark.circle"
        case .needsApproval, .locked, .needsRecoveryKey: "lock.circle"
        }
    }

    var isWarning: Bool {
        switch self {
        case .waiting, .downloadOnly, .unavailable, .notSynced, .needsApproval, .locked, .needsRecoveryKey: true
        case .connecting, .upToDate, .syncing, .off: false
        }
    }
}

extension UnsyncedInfo {
    var total: Int {
        [changedOnServer, replacedKeys, olderCopy, unreadable, other, tooLarge, refused].reduce(0) { $0 + Int($1) }
    }

    // Two keys per count rather than inflection markup, which reads verbatim when a catalog lacks it.
    func lines(selfHosted: Bool, restSynced: Bool) -> [String] {
        guard total > 0 else { return [] }
        var lines: [String] = []
        func line(_ count: UInt32, one: String, other: String) {
            guard count > 0 else { return }
            lines.append(count == 1 ? one : String(format: other, Int64(count)))
        }
        line(
            unreadable,
            one: String(localized: "1 item is in a form this version of TablePro can't read. Update TablePro to apply it."),
            other: String(localized: "%lld items are in a form this version of TablePro can't read. Update TablePro to apply them.")
        )
        line(
            replacedKeys,
            one: String(localized: "1 item was sent with keys your account has since replaced, so this Mac didn't apply it."),
            other: String(localized: "%lld items were sent with keys your account has since replaced, so this Mac didn't apply them.")
        )
        line(
            changedOnServer,
            one: String(localized: "1 item was changed on the server after your devices sent it, so this Mac didn't apply it."),
            other: String(localized: "%lld items were changed on the server after your devices sent them, so this Mac didn't apply them.")
        )
        line(
            olderCopy,
            one: String(localized: "The server sent an older version of 1 item, so this Mac kept the one it has."),
            other: String(localized: "The server sent older versions of %lld items, so this Mac kept the ones it has.")
        )
        line(
            other,
            one: String(localized: "1 item from TablePro Sync couldn't be read, so this Mac didn't apply it."),
            other: String(localized: "%lld items from TablePro Sync couldn't be read, so this Mac didn't apply them.")
        )
        line(
            tooLarge,
            one: String(localized: "1 change is too large to sync and stays on this Mac."),
            other: String(localized: "%lld changes are too large to sync and stay on this Mac.")
        )
        line(
            refused,
            one: String(localized: "1 change couldn't be uploaded and stays on this Mac."),
            other: String(localized: "%lld changes couldn't be uploaded and stay on this Mac.")
        )
        if replacedKeys > 0 {
            lines.append(String(localized: "If one of your devices was left out when your keys changed, approve it again."))
        }
        // A copy changed, rolled back or sent under replaced keys points at tampering, which SECURITY.md takes.
        let tampering = [changedOnServer, olderCopy, replacedKeys].contains(where: { $0 > 0 })
        let unexplained = [other, refused].contains(where: { $0 > 0 })
        if selfHosted, tampering || unexplained {
            lines.append(String(localized: "If this keeps happening, ask your administrator to check the server."))
        }
        if !selfHosted, tampering {
            lines.append(String(localized: "Report this to TablePro at security@tablepro.app."))
        }
        if !selfHosted, unexplained {
            lines.append(String(localized: "If this keeps happening, contact TablePro support at hello@tablepro.app."))
        }
        if restSynced {
            lines.append(String(localized: "Everything else is up to date."))
        }
        return lines
    }
}

// Only this button observes UpdateCenter, so an update check redraws it and not the pane.
private struct SyncUpdateActionButton: View {
    @ObservedObject private var updates = UpdateCenter.shared

    var body: some View {
        Button(updates.status.appUpdateTitle) {
            updates.performAppUpdateAction()
        }
        .disabled(!updates.isAppUpdateActionEnabled)
    }
}

// Reads like Time Machine's latest backup ("Today at 14:50") and moves to "Yesterday" without a reopen.
struct SyncLastSyncedText: View {
    let date: Date?

    private static let formatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.locale = .autoupdatingCurrent
        formatter.dateStyle = .medium
        formatter.timeStyle = .short
        formatter.doesRelativeDateFormatting = true
        return formatter
    }()

    var body: some View {
        if let date {
            TimelineView(.everyMinute) { context in
                let text = Self.formatter.string(from: min(date, context.date))
                // As in the Status row: a grouped form keeps the accessibility value a text was first given.
                Text(verbatim: text)
                    .id(text)
                    .accessibilityIdentifier("settings-sync-last-synced")
            }
        } else {
            Text("Never")
                .accessibilityIdentifier("settings-sync-last-synced")
        }
    }
}

#Preview {
    SyncSettingsView(settings: .constant(.default))
        .frame(width: 520, height: 500)
}
