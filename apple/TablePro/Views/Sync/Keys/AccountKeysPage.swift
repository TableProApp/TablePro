import SwiftUI
import TableProFFI

// Settings > Account > End-to-End Encryption.
internal struct AccountKeysPage: View {
    @ObservedObject var model: AccountKeysModel

    var body: some View {
        Form {
            if !model.notices.isEmpty {
                AccountKeyNoticesSection(model: model)
            }
            content
            if Self.showsResets(model.state.value) {
                ResetKeysSection(model: model.resets)
            }
        }
        .formStyle(.grouped)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(SettingsPage.accountEncryption.pageIdentifier)
        .task(id: model.generation) {
            await model.refresh()
        }
        .task {
            await model.watchRequests()
        }
        .modifier(AccountKeysPresentations(model: model))
    }

    // A reset needs keys on the account: kind 2 from an approved Mac, kind 3 from one waiting for approval or left out
    // of a key change, a lock a new sign-in clears says so, and every device shows a pending one (core ADR 0056,
    // Reset; 0106).
    private static func showsResets(_ state: KeyStateInfo?) -> Bool {
        switch state {
        case .approved?, .needsApproval?, .locked?: true
        case .noKeys?, .noDeviceStore?, .unknown?, .notIncluded?, .interactiveSignInRequired?, nil: false
        }
    }

    @ViewBuilder
    private var content: some View {
        switch model.state.value {
        case nil:
            Section {
                if let failure = model.state.failure {
                    AccountKeysFailureRow(message: failure, isRetrying: model.state.isLoading) {
                        Task { await model.reload() }
                    }
                } else {
                    AccountKeysLoadingRow(label: String(localized: "Checking your keys"))
                }
            }
        case .unknown?:
            Section {
                AccountKeysUnreadRow(model: model)
            }
        case .notIncluded?:
            Section {
                AccountKeysStatusRow(
                    symbol: "lock",
                    title: String(localized: "Not Included in Your Plan"),
                    message: String(
                        localized: """
                            End-to-end encryption protects everything TablePro Sync carries and Team Library's passwords. \
                            Your plan includes neither, so this Mac needs no keys.
                            """
                    )
                )
            }
        case .interactiveSignInRequired?:
            Section {
                AccountKeysStatusRow(
                    symbol: "person.crop.circle",
                    title: LicensePresentation.licenseKeySignInTitle,
                    message: String(
                        localized: "End-to-end encryption needs a sign-in to your TablePro account. This Mac keeps its data."
                    )
                )

                HStack {
                    Spacer()
                    AccountSignInRenewalButton()
                }
            }
        case .noDeviceStore?:
            Section {
                AccountKeysStatusRow(
                    symbol: "lock.slash",
                    title: String(localized: "This Mac Can't Keep Keys"),
                    message: String(localized: "Without a place to keep keys, TablePro Sync carries only team records without their secrets here.")
                )
            }
        case .noKeys?:
            AccountKeysSetUpSection(model: model)
        case .needsApproval(let request)?:
            AccountKeysApprovalNeededSection(model: model, hasOpenRequest: request != nil)
        case .locked(let cause)?:
            AccountKeysLockedSection(model: model, cause: cause)
        case .approved?:
            AccountKeysRecoverySection(model: model)
            if !model.requests.isEmpty {
                AccountKeysRequestsSection(model: model)
            }
            AccountKeysDevicesSection(model: model)
        }
    }
}

// Until a pass reads the key records: the page's pass ends in a state, or here in why it could not tell.
private struct AccountKeysUnreadRow: View {
    @ObservedObject var model: AccountKeysModel

    var body: some View {
        switch model.keysPass {
        case .notRun, .running:
            AccountKeysLoadingRow(label: String(localized: "Checking your keys"))
        case .failed(let message):
            AccountKeysFailureRow(message: message, isRetrying: false) {
                Task { await model.refresh() }
            }
        case .done:
            AccountKeysFailureRow(
                message: String(localized: "TablePro couldn't check your keys. Try again in a moment."),
                isRetrying: false
            ) {
                Task { await model.refresh() }
            }
        }
    }
}

private struct AccountKeyNoticesSection: View {
    @ObservedObject var model: AccountKeysModel

    var body: some View {
        Section(String(localized: "Alerts")) {
            ForEach(model.notices) { notice in
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    NoticeLabel(notice.text, severity: notice.severity)
                    Spacer(minLength: 12)
                    Button(String(localized: "Dismiss")) { Task { await model.dismiss(notice) } }
                        .fixedSize()
                        .disabled(model.dismissing != nil)
                }
            }
        }
    }
}

private struct AccountKeysSetUpSection: View {
    @ObservedObject var model: AccountKeysModel

    var body: some View {
        Section {
            LabeledContent {
                Button(String(localized: "Set Up…")) {
                    model.setUpRecoveryKey()
                }
                .fixedSize()
                .accessibilityIdentifier("account-keys-set-up")
            } label: {
                Text("Set up end-to-end encryption")
                Text("Your passwords, history and team secrets are sealed on this Mac before they sync. A recovery key you keep lets you add and remove devices.")
            }
        }
    }
}

private struct AccountKeysApprovalNeededSection: View {
    @ObservedObject var model: AccountKeysModel
    let hasOpenRequest: Bool

    var body: some View {
        Section {
            LabeledContent {
                Button(hasOpenRequest ? String(localized: "Show Request…") : String(localized: "Ask Another Device…")) {
                    model.askForApproval()
                }
                .fixedSize()
                .accessibilityIdentifier("account-keys-ask-approval")
            } label: {
                Text("Approve this Mac")
                Text("Your account already has keys. Approve this Mac from another device where you use TablePro.")
            }

            LabeledContent {
                Button(String(localized: "Use Recovery Key…")) {
                    model.useRecoveryKey()
                }
                .fixedSize()
                .accessibilityIdentifier("account-keys-use-recovery-key")
            } label: {
                Text("No other device at hand")
                Text("Use your recovery key instead. Your other devices then ask this Mac for approval.")
            }
        }
    }
}

private struct AccountKeysLockedSection: View {
    @ObservedObject var model: AccountKeysModel
    let cause: LockCauseTag

    var body: some View {
        Section {
            AccountKeysStatusRow(
                symbol: NoticeSeverity.warning.symbolName,
                tint: NoticeSeverity.warning.tint,
                title: AccountKeysText.lockTitle(cause),
                message: AccountKeysText.lockMessage(cause)
            )

            if AccountKeysText.canAskForApproval(cause) || AccountKeysText.canRecover(cause) {
                HStack(spacing: 8) {
                    Spacer()
                    if AccountKeysText.canRecover(cause) {
                        Button(String(localized: "Use Recovery Key…")) {
                            model.useRecoveryKey()
                        }
                        .accessibilityIdentifier("account-keys-use-recovery-key")
                    }
                    if AccountKeysText.canAskForApproval(cause) {
                        Button(String(localized: "Ask Another Device…")) {
                            model.askForApproval()
                        }
                        .accessibilityIdentifier("account-keys-ask-approval")
                    }
                }
            }

            if cause == .updateNeeded {
                if case .failed(let message) = model.keysPass {
                    NoticeLabel(message)
                } else if model.checkedJustNow {
                    RecentCheckLabel(expired: model.forgetCheck)
                }
                HStack(spacing: 8) {
                    Spacer()
                    Button(String(localized: "Check Again")) {
                        Task { await model.checkAgain() }
                    }
                    .disabled(model.keysPass == .running)
                    .accessibilityIdentifier("account-keys-check-again")
                }
            }
        }
    }
}

// The core looks for a held key at most once a minute when a person asks (core ADR 0051, Key suites).
internal struct RecentCheckLabel: View {
    let expired: () -> Void

    var body: some View {
        NoticeLabel(String(localized: "Checked just now. Try again in a minute."), severity: .info)
            .task {
                guard (try? await Task.sleep(for: .seconds(60))) != nil else { return }
                expired()
            }
    }
}

private struct AccountKeysRecoverySection: View {
    @ObservedObject var model: AccountKeysModel

    var body: some View {
        Section {
            LabeledContent {
                Button(String(localized: "Replace…")) {
                    model.replaceRecoveryKey()
                }
                .fixedSize()
                .accessibilityIdentifier("account-keys-replace")
            } label: {
                Text("Recovery key")
                Text("Keep it on paper or in a password manager. You need it to remove a lost device.")
            }
        } header: {
            Text("Recovery Key")
        }
    }
}

private struct AccountKeysRequestsSection: View {
    @ObservedObject var model: AccountKeysModel

    var body: some View {
        Section {
            ForEach(model.requests, id: \.request) { request in
                SettingsRecordRow(
                    title: AccountKeysText.deviceName(request.deviceName),
                    subtitle: subtitle(request)
                ) {
                    Button(String(localized: "Approve…")) {
                        model.approve(request)
                    }
                    .disabled(model.sheet != nil)
                    .fixedSize()
                    .accessibilityLabel(Text(String(
                        format: String(localized: "Approve %@"),
                        AccountKeysText.deviceName(request.deviceName)
                    )))
                }
            }
        } header: {
            Text("Waiting for Approval")
        } footer: {
            FormFooter {
                Text("Approve only a device you're signing in to right now.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func subtitle(_ request: ApprovalRequestInfo) -> String {
        let asked = AccountKeysText.date(microseconds: request.requestedAtUs)
        let when = String(format: String(localized: "Asked %@"), asked.formatted(.relative(presentation: .named)))
        return [AccountKeysText.platform(request.platform), when].compactMap { $0 }.joined(separator: ", ")
    }
}

private struct AccountKeysDevicesSection: View {
    @ObservedObject var model: AccountKeysModel

    var body: some View {
        Section {
            // A list that did not load says so even over the one read before, whose rows may have changed since.
            if let failure = model.devices.failure {
                AccountKeysFailureRow(message: failure, isRetrying: model.devices.isLoading) {
                    Task { await model.reload() }
                }
            } else if model.devices.value == nil {
                AccountKeysLoadingRow(label: String(localized: "Loading devices"))
            }

            ForEach(model.sortedDevices, id: \.keyDevice) { device in
                AccountKeyDeviceRow(
                    device: device,
                    isRemoving: model.removing == device.keyDevice,
                    isDisabled: model.removing != nil || model.sheet != nil
                ) {
                    if device.device == nil {
                        Task { await model.remove(device) }
                    } else {
                        model.pendingRemoval = .keyDevice(device)
                    }
                }
            }

            SettingsHelpRow("Removing a device signs it out and changes your keys, so it can't read anything new. You need your recovery key.")
        } header: {
            Text("Devices With Your Keys")
        }
    }
}

private struct AccountKeyDeviceRow: View {
    let device: AccountDeviceInfo
    let isRemoving: Bool
    let isDisabled: Bool
    let onRemove: () -> Void

    // A device whose row is gone but whose keys have not changed yet: the removal waits for the recovery key.
    private var awaitsKeyChange: Bool {
        device.device == nil && !device.thisDevice
    }

    private var subtitle: String {
        let added = device.addedAtUs.map {
            AccountKeysText.date(microseconds: $0).formatted(date: .abbreviated, time: .omitted)
        }
        if device.thisDevice {
            guard let added else { return String(localized: "This Mac") }
            return String(format: String(localized: "This Mac, added %@"), added)
        }
        let platform = AccountKeysText.platform(device.platform)
        if awaitsKeyChange {
            guard let platform else { return String(localized: "Removed, keys not changed yet") }
            return String(format: String(localized: "%@, removed, keys not changed yet"), platform)
        }
        guard let added else { return platform ?? "" }
        guard let platform else { return String(format: String(localized: "Added %@"), added) }
        return String(format: String(localized: "%1$@, added %2$@"), platform, added)
    }

    var body: some View {
        SettingsRecordRow(title: AccountKeysText.deviceName(device.name), subtitle: subtitle) {
            if isRemoving {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel(Text("Removing"))
            } else if !device.thisDevice {
                Button(awaitsKeyChange ? String(localized: "Finish…") : String(localized: "Remove…"), action: onRemove)
                    .disabled(isDisabled)
                    .fixedSize()
                    .accessibilityLabel(Text(String(
                        format: awaitsKeyChange ? String(localized: "Finish removing %@") : String(localized: "Remove %@"),
                        AccountKeysText.deviceName(device.name)
                    )))
            }
        }
        .contextMenu {
            if !device.thisDevice, !isRemoving, !isDisabled {
                Button(awaitsKeyChange ? String(localized: "Finish…") : String(localized: "Remove…"), action: onRemove)
            }
        }
    }
}

internal struct AccountKeysStatusRow: View {
    let symbol: String
    var tint: Color = .secondary
    let title: String
    let message: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: symbol)
                .foregroundStyle(tint)
                .frame(width: 16)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: title)

                Text(verbatim: message)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

internal struct AccountKeysLoadingRow: View {
    let label: String

    var body: some View {
        HStack(spacing: 8) {
            ProgressView()
                .controlSize(.small)
                .accessibilityHidden(true)
            Text(verbatim: label)
                .foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
    }
}

private struct AccountKeysFailureRow: View {
    let message: String
    let isRetrying: Bool
    let onRetry: () -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            NoticeLabel(message)

            Spacer(minLength: 12)

            if isRetrying {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel(Text("Loading"))
            } else {
                Button(String(localized: "Try Again"), action: onRetry)
                    .fixedSize()
            }
        }
        .accessibilityElement(children: .contain)
    }
}
