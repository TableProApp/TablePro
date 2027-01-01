//
//  TeamKeysPage.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// Settings > Account > Teams > a team: its end-to-end keys (core ADR 0056, Teams).
internal struct TeamKeysPage: View {
    @StateObject private var model: TeamKeysModel
    @StateObject private var encryption: TeamEncryptionModel
    @ObservedObject private var featureAccess = FeatureAccess.shared
    @ObservedObject private var vaults = TeamVaults.shared
    private let manage: URL?
    private let openPortal: (URL) -> Void

    init(team: TeamKeysTeam, manage: URL?, openPortal: @escaping (URL) -> Void) {
        self.init(
            model: TeamKeysModel(team: team),
            encryption: TeamEncryptionModel(team: team),
            manage: manage,
            openPortal: openPortal
        )
    }

    init(
        model: @autoclosure @escaping () -> TeamKeysModel,
        encryption: @autoclosure @escaping () -> TeamEncryptionModel,
        manage: URL?,
        openPortal: @escaping (URL) -> Void
    ) {
        _model = StateObject(wrappedValue: model())
        _encryption = StateObject(wrappedValue: encryption())
        self.manage = manage
        self.openPortal = openPortal
    }

    // A license key's sign-in reads no member names, holds no keys and confirms no one (core ADR 0112).
    private var signedInWithLicenseKey: Bool {
        featureAccess.state.signInMethod == .licenseKey
    }

    var body: some View {
        Form {
            if signedInWithLicenseKey {
                TeamLicenseKeySignInSection()
            } else {
                teamKeys
            }

            if let manage {
                Section {
                    Button(String(localized: "Manage on the Web…")) { openPortal(manage) }
                }
            }
        }
        .formStyle(.grouped)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-page-team-keys")
        .task(id: signedInWithLicenseKey) {
            guard !signedInWithLicenseKey else { return }
            // Offline the last list stays, or none shows: this page is the team's, and says its own failures.
            async let list = try? vaults.load(model.team.id)
            await model.refresh()
            _ = await list
            await encryption.refresh()
        }
        .sheet(item: $model.sheet) { sheet in
            switch sheet {
            case .confirm(let member):
                TeamMemberConfirmSheet(model: model, member: member, opensLibrary: encryption.status.isOn)
            case .keyChange(let member):
                TeamKeyChangeSheet(
                    model: model,
                    member: member,
                    opensLibrary: encryption.status.isOn,
                    allowsUncompared: !model.mustCompare(member.account)
                )
            case .heldRestart:
                TeamRestartHeldSheet(model: model)
            case .restart:
                TeamRestartSheet(model: model, encryption: encryption)
            case .ownWords:
                TeamOwnWordsSheet(model: model)
            }
        }
        .modifier(TeamEncryptionPresentations(model: encryption, openSeats: manage.map { url in { openPortal(url) } }))
        .errorAlert($model.failure) { $0.presentation }
        .messageAlert(isPresented: $model.asksRotation) { [model] in
            .command(
                String(localized: "Rotate the Team Key?"),
                message: TeamKeysPresentation.rotationMessage(encrypted: encryption.status.isOn),
                verb: String(localized: "Rotate")
            ) {
                Task { await model.rotate() }
            }
        }
        .messageAlert(isPresented: $model.asksRotationWithoutThem) { [model] in
            let members = model.rotationWaitsFor
            return .command(
                String(format: String(localized: "Rotate the Team Key Without %@?"), TeamKeysPresentation.names(members)),
                message: String(
                    localized: """
                        They can't open anything the team shares after this until an owner or admin confirms them again, which may \
                        take a newer version of TablePro. Everyone else who is confirmed gets the new key.
                        """
                ),
                verb: String(localized: "Rotate")
            ) {
                Task { await model.rotate(without: members.map(\.account)) }
            }
        }
        .messageAlert($model.pendingReconfirm) { [model] device in
            .command(
                device.deviceName.map { String(format: String(localized: "Confirm “%@” Again?"), $0) }
                    ?? String(localized: "Confirm This Device Again?"),
                message: String(
                    localized: "Confirming it again rotates the team key. Every confirmed member, that device included, gets the new key."
                ),
                verb: String(localized: "Rotate Team Key")
            ) {
                Task { await model.rotate() }
            }
        }
    }

    @ViewBuilder
    private var teamKeys: some View {
        TeamVaultsSection(team: VaultTeam(id: model.team.id, name: model.team.name), vaults: vaults)

        TeamEncryptionSection(model: encryption)

        TeamKeyStatusSection(model: model, encrypted: encryption.status.isOn, isPaused: vaults.isPaused(model.team.id))

        if !model.notices.isEmpty {
            TeamKeyNoticesSection(model: model)
        }

        if let snapshot = model.snapshot {
            TeamMembersSection(model: model, snapshot: snapshot)

            if model.team.managesKeys, !snapshot.stoppedDevices.isEmpty {
                TeamStoppedDevicesSection(model: model, snapshot: snapshot)
            }
        }

        if !model.credentials.isEmpty {
            TeamCredentialsSection(credentials: model.credentials)
        }

        // With vaults, each one's own page has it.
        if !vaults.offersVaults(model.team.id) {
            VaultHistorySection(vaultID: model.team.id)
        }

        Section {
            Button(String(localized: "Show My Words…")) { model.sheet = .ownWords }
        }
    }
}

private struct TeamKeyStatusSection: View {
    @ObservedObject var model: TeamKeysModel
    // Its library waits on the team key too, not only its passwords.
    let encrypted: Bool
    let isPaused: Bool

    var body: some View {
        Section(String(localized: "Team Key")) {
            if let status = model.status {
                row(status)
            } else if model.isLoading {
                HStack(spacing: 8) {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityHidden(true)
                    Text("Loading team keys")
                        .foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }

            if let failure = model.loadFailure {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    NoticeLabel(failure)
                    Spacer(minLength: 12)
                    if model.isLoading {
                        ProgressView()
                            .controlSize(.small)
                            .accessibilityLabel(Text("Loading"))
                    } else {
                        Button(String(localized: "Try Again")) { Task { await model.refresh() } }
                            .fixedSize()
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func row(_ status: TeamKeyStatus) -> some View {
        switch status {
        case .ended:
            NoticeLabel(
                String(localized: "This team's keys ended on this Mac. An owner needs to create a new team and share its connections again."),
                severity: .error
            )
        case .updateNeeded:
            actionRow(NoticeLabel(TeamKeysFailureText.updateNeeded), title: String(localized: "Check Again")) {
                Task { await model.checkAgain() }
            }
            if model.checkedJustNow {
                RecentCheckLabel(expired: model.forgetCheck)
            }
        case .stoppedCatchUp(let version):
            NoticeLabel(stoppedText(version))
        case .restoreWait:
            NoticeLabel(
                String(localized: "The server lost a team key in a restore. This Mac waits until the device that made it sends it again, then carries on by itself."),
                severity: .info
            )
        case .restartHeld:
            actionRow(
                NoticeLabel(String(localized: "The team key was started over. Compare the words of the owner who did it before this Mac uses it.")),
                title: String(localized: "Compare Words…")
            ) { model.sheet = .heldRestart }
        case .newestKeyWaits(let wait):
            actionRow(NoticeLabel(TeamKeysPresentation.newestKeyWaitsText(wait)), title: String(localized: "Compare Words…")) {
                model.compareForNewestKey()
            }
        case .noKeys(let canCreate):
            if canCreate, isPaused {
                Text("This team has no keys yet. You can create them once its plan or the server's license is renewed.")
                    .foregroundStyle(.secondary)
            } else if canCreate {
                actionRow(
                    Text(verbatim: encrypted
                        ? String(localized: "This team has no keys yet. Create them to share connections and queries with the team.")
                        : String(localized: "This team has no keys yet. Create them to share passwords with the team end-to-end."))
                        .fixedSize(horizontal: false, vertical: true),
                    title: String(localized: "Create Team Keys")
                ) { Task { await model.createKeys() } }
            } else {
                Text("The team's owner hasn't set up its keys yet.")
                    .foregroundStyle(.secondary)
            }
        case .readingKeys:
            NoticeLabel(
                String(localized: "This Mac is still reading the team's keys from the server, and carries on by itself."),
                severity: .info
            )
        case .noHolderLeft(let canRestart):
            if canRestart {
                actionRow(
                    NoticeLabel(encrypted
                        ? String(localized: "No one on this team holds the current team key, so no one can open its library. Start it over to use it again.")
                        : String(localized: "No one on this team holds the current team key. Start it over to share passwords with the team again.")),
                    title: String(localized: "Start Over…")
                ) { model.sheet = .restart }
            } else {
                NoticeLabel(String(localized: "No one on this team holds the current team key. An owner needs to start it over."))
            }
        case .awaitingConfirmation:
            actionRow(
                Text("Waiting for an owner or admin to confirm you. Show them your words so they can compare.")
                    .fixedSize(horizontal: false, vertical: true),
                title: String(localized: "Show My Words…")
            ) { model.sheet = .ownWords }
        case .awaitingAnotherAdmin:
            actionRow(
                NoticeLabel(String(localized: """
                    You're this team's only owner or admin, so no one here can confirm you. In the web portal, make a \
                    member who holds the team key an admin, then show them your words.
                    """)),
                title: String(localized: "Show My Words…")
            ) { model.sheet = .ownWords }
            Text("""
                If you got back in with your recovery key, you don't need an admin. Remove anyone you don't know from the \
                team, then replace your recovery key. You get the team key the next time a teammate who holds it syncs.
                """)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        case .rotationDue:
            actionRow(
                NoticeLabel(encrypted
                    ? String(localized: "A team key change is due. Changes to this team's library go up once a computer that holds the key finishes it.")
                    : String(localized: "A team key rotation is due. New passwords for this team wait until the key is rotated.")),
                title: String(localized: "Rotate Team Key…")
            ) { model.asksRotation = true }
            if model.team.managesKeys {
                Text(verbatim: String(localized: """
                    If you used your recovery key on another computer, confirm everyone there, and the key changes by itself. \
                    To change it from here instead, check who is on this team first. Everyone marked Confirmed gets the new \
                    key, and a lost computer may have confirmed someone.
                    """))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        case .rotationWaits(let members):
            if model.team.managesKeys {
                actionRow(
                    NoticeLabel(TeamKeysPresentation.rotationWaitsText(for: members, managesKeys: model.team.managesKeys)),
                    title: String(localized: "Rotate Without Them…")
                ) { model.asksRotationWithoutThem = true }
            } else {
                NoticeLabel(TeamKeysPresentation.rotationWaitsText(for: members, managesKeys: model.team.managesKeys))
            }
        case .holder(let version):
            LabeledContent(String(localized: "Team key")) {
                Text(String(format: String(localized: "Version %lld"), Int64(version)))
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }
            Text(verbatim: encrypted
                ? String(localized: "This Mac holds the team key and can open this team's library.")
                : String(localized: "This Mac holds the team key and can share passwords with the team."))
                .foregroundStyle(.secondary)
        }
    }

    private func stoppedText(_ version: UInt32?) -> String {
        guard let version else {
            return String(localized: "This Mac stopped using the team key: it couldn't verify a newer version. An owner or admin needs to confirm this Mac again.")
        }
        return String(
            format: String(localized: """
                This Mac stopped using the team key at version %lld: it couldn't verify a newer one. It goes on once the key is \
                rotated by someone it trusted at that version, usually the person who made it, or by you on another computer. \
                TablePro has let the owners and admins know.
                """),
            Int64(version)
        )
    }

    private func actionRow(_ label: some View, title: String, action: @escaping () -> Void) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            label
            Spacer(minLength: 12)
            Button(title, action: action)
                .fixedSize()
                .disabled(model.work != nil || model.isChecking)
        }
    }
}

// In place of a team's keys, on its page and on a vault's.
internal struct TeamLicenseKeySignInSection: View {
    var body: some View {
        Section {
            AccountKeysStatusRow(
                symbol: "person.crop.circle",
                title: LicensePresentation.licenseKeySignInTitle,
                message: String(
                    localized: "Sign in to your TablePro account to see this team's members and share passwords with it. This Mac keeps its data."
                )
            )

            HStack {
                Spacer()
                AccountSignInRenewalButton()
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("team-keys-license-key-sign-in")
    }
}

internal struct TeamKeyNoticesSection: View {
    @ObservedObject var model: TeamKeysModel

    var body: some View {
        Section(String(localized: "Alerts")) {
            ForEach(model.notices) { notice in
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    NoticeLabel(notice.text, severity: notice.severity)
                    Spacer(minLength: 12)
                    if let action = notice.action {
                        Button(String(localized: "Compare…")) { model.noticeAction(action) }
                            .fixedSize()
                    }
                    Button(String(localized: "Dismiss")) { Task { await model.dismiss(notice) } }
                        .fixedSize()
                        .disabled(model.work != nil)
                }
            }
        }
    }
}

private struct TeamMembersSection: View {
    @ObservedObject var model: TeamKeysModel
    let snapshot: TeamKeysSnapshot

    var body: some View {
        Section(String(localized: "Members")) {
            if snapshot.members.isEmpty {
                Text("No members yet.")
                    .foregroundStyle(.secondary)
            }
            ForEach(snapshot.members) { member in
                SettingsRecordRow(
                    title: TeamKeysPresentation.memberTitle(member),
                    subtitle: TeamKeysPresentation.statusText(of: member),
                    value: TeamKeysPresentation.roleName(member.role)
                ) {
                    TeamMemberKeyButton(model: model, member: member)
                }
            }
        }
    }
}

// What this person can do about a member's keys, on the team's page and on a vault's.
internal struct TeamMemberKeyButton: View {
    @ObservedObject var model: TeamKeysModel
    let member: TeamMemberKeys

    var body: some View {
        if model.work == .confirming(member.account) || model.work == .accepting(member.account)
            || model.work == .comparing(member.account) {
            ProgressView()
                .controlSize(.small)
                .accessibilityLabel(Text("Working"))
        } else {
            switch model.action(for: member) {
            case .confirm:
                Button(String(localized: "Confirm…")) { model.sheet = .confirm(member) }
                    .fixedSize()
                    .disabled(model.work != nil)
                    .accessibilityLabel(Text(String(format: String(localized: "Confirm %@"), member.displayName)))
            case .compareAgain:
                Button(String(localized: "Compare Words…")) { model.sheet = .confirm(member) }
                    .fixedSize()
                    .disabled(model.work != nil)
                    .accessibilityLabel(Text(String(format: String(localized: "Compare %@'s words"), member.displayName)))
            case .compareKeyChange:
                Button(String(localized: "Compare…")) { model.sheet = .keyChange(member) }
                    .fixedSize()
                    .disabled(model.work != nil)
                    .accessibilityLabel(Text(String(format: String(localized: "Compare %@'s words"), member.displayName)))
            case nil:
                EmptyView()
            }
        }
    }
}

internal struct TeamStoppedDevicesSection: View {
    @ObservedObject var model: TeamKeysModel
    let snapshot: TeamKeysSnapshot

    var body: some View {
        Section {
            ForEach(snapshot.stoppedDevices) { device in
                SettingsRecordRow(title: title(device), subtitle: subtitle(device)) {
                    if model.canReconfirm(device) {
                        Button(String(localized: "Confirm Again…")) { model.pendingReconfirm = device }
                            .fixedSize()
                            .disabled(model.work != nil)
                    }
                }
            }
        } header: {
            Text("Stopped Devices")
        } footer: {
            FormFooter {
                Text("""
                    These devices couldn't verify a newer team key and stopped using it. An owner or admin who held the version a \
                    device stopped at confirms it again by rotating the key.
                    """)
            }
        }
    }

    private func title(_ device: TeamStoppedDevice) -> String {
        let owner = device.ownerName ?? snapshot.member(device.account)?.displayName
        switch (owner, device.deviceName) {
        case let (owner?, deviceName?):
            return String(format: String(localized: "%1$@'s %2$@"), owner, deviceName)
        case let (owner?, nil):
            return String(format: String(localized: "%@'s device"), owner)
        case (nil, _):
            return String(localized: "A member's device")
        }
    }

    private func subtitle(_ device: TeamStoppedDevice) -> String {
        if device.canReconfirm {
            return String(format: String(localized: "Stopped at version %lld"), Int64(device.version))
        }
        if device.isConfirmedAgain {
            return String(
                format: String(
                    localized: "Stopped at version %lld. You confirmed it again. If it stays here after it syncs, replace your recovery key."
                ),
                Int64(device.version)
            )
        }
        return String(
            format: String(localized: "Stopped at version %lld. Only an owner or admin who held it can confirm it again."),
            Int64(device.version)
        )
    }
}

internal struct TeamCredentialsSection: View {
    let credentials: [TeamCredentialToRotate]
    var inVault = false

    var body: some View {
        Section {
            ForEach(credentials) { credential in
                SettingsRecordRow(
                    title: credential.connectionName ?? String(localized: "A team connection"),
                    subtitle: TeamKeysPresentation.secretName(credential.fieldKey) {
                        TeamKeysPresentation.driverFieldLabel($0, driver: credential.driver)
                    }
                )
            }
        } header: {
            Text(verbatim: inVault ? String(localized: "Passwords to Change") : String(localized: "Credentials to Rotate"))
        } footer: {
            FormFooter {
                Text(verbatim: inVault
                    ? String(localized: """
                        Someone who is no longer in this vault could read these. Change them on the database servers, then save the new \
                        ones in the vault's connections.
                        """)
                    : String(localized: "Someone who left this team could read these before they left. Change them on the database servers, then save the new ones in TablePro."))
            }
        }
    }
}
