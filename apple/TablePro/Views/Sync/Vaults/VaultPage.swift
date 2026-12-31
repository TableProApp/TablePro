//
//  VaultPage.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// Settings > Account > Teams > a team > a vault: its people, its key on this Mac, its name, and the way out.
internal struct VaultPage: View {
    @StateObject private var model: VaultPageModel
    @ObservedObject private var featureAccess = FeatureAccess.shared
    private let leavePage: () -> Void

    init(vaultID: String, team: VaultTeam, leavePage: @escaping () -> Void) {
        self.init(model: VaultPageModel(vaultID: vaultID, team: team), leavePage: leavePage)
    }

    init(model: @autoclosure @escaping () -> VaultPageModel, leavePage: @escaping () -> Void) {
        _model = StateObject(wrappedValue: model())
        self.leavePage = leavePage
    }

    private var signedInWithLicenseKey: Bool {
        featureAccess.state.signInMethod == .licenseKey
    }

    var body: some View {
        Form {
            if signedInWithLicenseKey {
                TeamLicenseKeySignInSection()
            } else {
                content
            }
        }
        .formStyle(.grouped)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-page-vault")
        // On the page: a section that scrolled away takes the sheets it holds with it.
        .background {
            if let vault = model.vault, let keys = model.keys {
                Color.clear.modifier(VaultPresentations(model: model, keys: keys, vault: vault))
            }
        }
        .task(id: signedInWithLicenseKey) {
            guard !signedInWithLicenseKey else { return }
            await model.load()
        }
        .onChange(of: model.isGone) { isGone in
            if isGone { leavePage() }
        }
    }

    @ViewBuilder
    private var content: some View {
        if let failure = model.loadFailure {
            VaultLoadFailureSection(failure: failure) { Task { await model.load() } }
        }

        if let vault = model.vault {
            if let keys = model.keys {
                VaultContent(model: model, keys: keys, vault: vault)
            } else {
                VaultOutsiderContent(vault: vault, team: model.team)
            }
        } else if !model.hasLoaded {
            Section {
                HStack(spacing: 8) {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityHidden(true)
                    Text("Loading vault")
                        .foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }
        } else if model.loadFailure == nil {
            Section {
                Text("This vault isn't there anymore, or you're no longer in it.")
                    .foregroundStyle(.secondary)
            }
        }
    }
}

internal struct VaultLoadFailureSection: View {
    var title: String?
    let failure: String
    let retry: () -> Void

    var body: some View {
        Section {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                NoticeLabel(failure)
                Spacer(minLength: 12)
                Button(String(localized: "Try Again"), action: retry)
                    .fixedSize()
            }
        } header: {
            if let title {
                Text(verbatim: title)
            }
        }
    }
}

// A team admin sees every vault's name and people, and changes nothing in one they are not in (core ADR 0160).
private struct VaultOutsiderContent: View {
    let vault: VaultInfo
    let team: VaultTeam

    var body: some View {
        Section {
            NoticeLabel(
                String(
                    format: String(localized: """
                        You're not in this vault, so you can't open it or change it. You see its name and people because you're an admin of \
                        “%@”. Someone with “Can manage” in it can add you.
                        """),
                    team.name
                ),
                severity: .info
            )
            .accessibilityIdentifier("vault-not-in-it")
        }

        Section(String(localized: "People")) {
            ForEach(vault.people, id: \.person.account) { member in
                VaultPersonRow(
                    title: VaultText.title(member.person),
                    status: VaultText.status(of: member, keys: nil, teamName: team.name, vaultHasKey: vault.hasKey, readerOpensIt: false)
                ) {
                    Text(verbatim: VaultText.permission(of: member))
                        .foregroundStyle(.secondary)
                }
            }
        }
    }
}

private struct VaultContent: View {
    @ObservedObject var model: VaultPageModel
    @ObservedObject var keys: TeamKeysModel
    let vault: VaultInfo

    var body: some View {
        if let failure = model.keysFailure {
            VaultLoadFailureSection(failure: failure) { Task { await model.load() } }
        }

        if let note = model.note {
            Section {
                VaultKeyNoteRow(note: note, isWorking: model.work == .startingKey || keys.work == .creating, isDisabled: isBusy) { perform($0) }
            }
        }

        if !model.hasSeat {
            Section {
                NoticeLabel(VaultText.noSeatNote(team: model.team.name), severity: .info)
                    .accessibilityIdentifier("vault-no-seat")
            }
        } else if model.isPaused {
            Section {
                NoticeLabel(model.manages ? VaultText.pausedNote : TeamLibrarySyncDescription.pausedNote, severity: .info)
                    .accessibilityIdentifier("vault-paused")
            }
        }

        if !keys.notices.isEmpty {
            TeamKeyNoticesSection(model: keys)
        }

        people

        if !keys.credentials.isEmpty {
            TeamCredentialsSection(credentials: keys.credentials, inVault: true)
        }

        if model.manages, let snapshot = keys.snapshot, !snapshot.stoppedDevices.isEmpty {
            TeamStoppedDevicesSection(model: keys, snapshot: snapshot)
        }

        if model.takesChanges {
            naming
        }

        Section {
            Button(String(localized: "Show My Words…")) { keys.sheet = .ownWords }
            if model.canLeave {
                HStack(spacing: 8) {
                    Button(String(localized: "Leave Vault…")) { Task { await model.askToLeave() } }
                        .disabled(isBusy)
                        .accessibilityIdentifier("vault-leave")
                    VaultWorkIndicator(isWorking: model.work == .leaving)
                }
            }
            if vault.canDelete {
                HStack(spacing: 8) {
                    Button(String(localized: "Delete Vault…"), role: .destructive) { model.asksDeletion = true }
                        .disabled(isBusy)
                        .accessibilityIdentifier("vault-delete")
                    VaultWorkIndicator(isWorking: model.work == .deleting)
                }
            }
        }
    }

    private var isBusy: Bool { model.work != nil || keys.work != nil }

    private var people: some View {
        Section {
            ForEach(vault.people, id: \.person.account) { member in
                VaultPersonRow(
                    title: VaultText.title(member.person),
                    status: VaultText.status(
                        of: member,
                        keys: keys.snapshot?.member(member.person.account),
                        teamName: model.team.name,
                        vaultHasKey: vault.hasKey,
                        readerOpensIt: keys.snapshot?.holder == true
                    )
                ) {
                    if let member = keys.snapshot?.member(member.person.account) {
                        TeamMemberKeyButton(model: keys, member: member)
                    }
                    permission(of: member)
                }
            }
            if model.takesChanges {
                Button(String(localized: "Add People…")) { model.addsPeople = true }
                    .disabled(isBusy)
                    .accessibilityIdentifier("vault-add-people")
            }
        } header: {
            Text("People")
        } footer: {
            FormFooter {
                Text(verbatim: VaultText.peopleNote(of: vault))
            }
        }
    }

    @ViewBuilder
    private func permission(of member: VaultMemberInfo) -> some View {
        let name = VaultText.name(member.person)
        let account = member.person.account
        if model.work == .changingRole(account) || model.work == .removing(account) {
            ProgressView()
                .controlSize(.small)
                .accessibilityLabel(Text("Working"))
        } else if model.canChangeRole(of: member) {
            VaultPermissionMenu(name: name, role: member.role, removeTitle: String(localized: "Remove from Vault…")) { role in
                Task { await model.setRole(role, of: member) }
            } remove: {
                Task { await model.askToRemove(member) }
            }
            .disabled(isBusy)
        } else {
            Text(verbatim: VaultText.permission(of: member))
                .foregroundStyle(.secondary)
            if model.canRemove(member) {
                Button(String(localized: "Remove…")) { Task { await model.askToRemove(member) } }
                    .fixedSize()
                    .disabled(isBusy)
                    .accessibilityLabel(Text(String(format: String(localized: "Remove %1$@ from %2$@"), name, model.title)))
            }
        }
    }

    private var naming: some View {
        Section {
            HStack(spacing: 8) {
                TextField(String(localized: "Name"), text: $model.name)
                    .onSubmit { rename() }
                    .accessibilityIdentifier("vault-name-field")
                if model.work == .renaming {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityLabel(Text("Working"))
                } else {
                    Button(String(localized: "Rename")) { rename() }
                        .fixedSize()
                        .disabled(!model.canRename)
                }
            }
        } footer: {
            FormFooter { Text(verbatim: VaultText.nameNote) }
        }
    }

    private func rename() {
        Task { await model.rename() }
    }

    private func perform(_ action: VaultKeyAction) {
        switch action {
        case .start:
            Task { await model.startKey() }
        case .createTeamKeys:
            Task { await keys.createKeys() }
        case .compare(let account, let keysChanged):
            guard let member = member(account) else { return }
            let isChange = member.status == .alert || (keysChanged && member.status != .wordsDiffer)
            keys.sheet = isChange ? .keyChange(member) : .confirm(member)
        case .showMyWords:
            keys.sheet = .ownWords
        case .checkAgain:
            Task { await keys.checkAgain() }
        case .compareRestart:
            keys.sheet = .heldRestart
        case .changeKeyWithoutThem:
            keys.asksRotationWithoutThem = true
        }
    }

    // The team's list can come after the vault's, and the words are read by account alone.
    private func member(_ account: String) -> TeamMemberKeys? {
        keys.snapshot?.member(account) ?? vault.people.first { $0.person.account == account }.map {
            TeamMemberKeys(
                account: account,
                name: $0.person.name,
                email: $0.person.email,
                isYou: $0.person.isSelf,
                role: $0.role,
                status: .awaitingConfirmation,
                isHolder: false
            )
        }
    }
}

private struct VaultKeyNoteRow: View {
    let note: VaultKeyNote
    let isWorking: Bool
    let isDisabled: Bool
    let perform: (VaultKeyAction) -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            NoticeLabel(note.fullText, severity: note.severity)
                .accessibilityIdentifier("vault-key-note")
            if let action = note.action {
                Spacer(minLength: 12)
                if isWorking {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityLabel(Text("Working"))
                } else {
                    Button(action.title) { perform(action) }
                        .fixedSize()
                        .disabled(isDisabled)
                        .accessibilityIdentifier("vault-key-action")
                }
            }
        }
    }
}

internal struct VaultPersonRow<Trailing: View>: View {
    let title: String
    let status: String?
    @ViewBuilder let trailing: Trailing

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: title)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(title)
                if let status {
                    Text(verbatim: status)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            trailing
        }
        .accessibilityElement(children: .contain)
    }
}

internal struct VaultPermissionMenu: View {
    let name: String
    let role: TeamRoleTag
    let removeTitle: String
    let change: (TeamRoleTag) -> Void
    let remove: () -> Void

    var body: some View {
        Menu(VaultText.roleName(role)) {
            Picker(String(localized: "Permission"), selection: Binding(get: { role }, set: { change($0) })) {
                ForEach(VaultDraft.roles, id: \.self) { role in
                    Text(verbatim: VaultText.roleName(role)).tag(role)
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()
            Divider()
            Button(removeTitle, action: remove)
        }
        .fixedSize()
        .accessibilityLabel(Text(String(format: String(localized: "Permission for %1$@, %2$@"), name, VaultText.roleName(role))))
    }
}

private struct VaultPresentations: ViewModifier {
    @ObservedObject var model: VaultPageModel
    @ObservedObject var keys: TeamKeysModel
    let vault: VaultInfo

    func body(content: Content) -> some View {
        content
            .sheet(item: $keys.sheet) { sheet in
                switch sheet {
                case .confirm(let member):
                    TeamMemberConfirmSheet(model: keys, member: member, opensLibrary: true)
                case .keyChange(let member):
                    TeamKeyChangeSheet(
                        model: keys,
                        member: member,
                        opensLibrary: true,
                        allowsUncompared: !model.mustCompare(member.account)
                    )
                case .heldRestart:
                    TeamRestartHeldSheet(model: keys)
                case .ownWords:
                    TeamOwnWordsSheet(model: keys)
                // Starting a key over is the team page's, for a team's first vault.
                case .restart:
                    EmptyView()
                }
            }
            .background {
                Color.clear
                    .sheet(isPresented: $model.addsPeople) { AddVaultPeopleSheet(model: model, vault: vault) }
            }
            .background {
                Color.clear
                    .sheet(isPresented: $model.asksDeletion) { DeleteVaultSheet(model: model, vault: vault) }
            }
            .errorAlert($model.failure) { $0.presentation }
            .background {
                Color.clear
                    .errorAlert($keys.failure) { $0.presentation }
            }
            // Return never answers a question that takes a vault from someone.
            .messageAlert($model.pendingRemoval) { [model] removal in
                let person = VaultText.name(removal.member.person)
                let remove: @MainActor () -> Void = { Task { await model.remove(removal) } }
                if let risk = removal.risk {
                    let question = VaultText.riskyRemoval(of: removal.member.person, from: model.title, risk)
                    return .loss(question.title, message: question.message, verb: String(localized: "Remove from Vault"), onConfirm: remove)
                }
                let question = VaultText.removal(of: person, from: model.title)
                return .loss(question.title, message: question.message, verb: String(localized: "Remove"), onConfirm: remove)
            }
            .messageAlert($model.pendingLeave) { [model] leaving in
                let question = VaultText.leaving(
                    vault: model.title,
                    unsent: leaving.unsent,
                    isOnlyHolder: leaving.isOnlyHolder
                )
                let leave: @MainActor () -> Void = { Task { await model.leave(leaving) } }
                return .loss(question.title, message: question.message, verb: String(localized: "Leave"), onConfirm: leave)
            }
            .messageAlert(isPresented: $keys.asksRotationWithoutThem) { [keys] in
                let members = keys.rotationWaitsFor
                return .command(
                    String(format: String(localized: "Change the Key Without %@?"), TeamKeysPresentation.names(members)),
                    message: String(localized: """
                        They can't open this vault after this until someone with “Can manage” confirms them again, which may take a newer \
                        version of TablePro. Everyone else who is confirmed gets the new key.
                        """),
                    verb: String(localized: "Change Key")
                ) {
                    Task { await keys.rotate(without: members.map(\.account)) }
                }
            }
            .messageAlert($keys.pendingReconfirm) { [keys] device in
                .command(
                    device.deviceName.map { String(format: String(localized: "Confirm “%@” Again?"), $0) }
                        ?? String(localized: "Confirm This Device Again?"),
                    message: String(localized: "Confirming it again changes the vault's key. Everyone who is confirmed gets the new one, that device included."),
                    verb: String(localized: "Confirm")
                ) {
                    Task { await keys.rotate() }
                }
            }
    }
}
