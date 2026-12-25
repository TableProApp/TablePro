import SwiftUI

enum ProfileEditorRoute: Identifiable {
    case newCredential
    case credential(CredentialProfile)
    case newSSH
    case ssh(SSHProfile)

    var id: String {
        switch self {
        case .newCredential: "new-credential"
        case .credential(let profile): "credential-\(profile.id.uuidString)"
        case .newSSH: "new-ssh"
        case .ssh(let profile): "ssh-\(profile.id.uuidString)"
        }
    }

    var credentialProfile: CredentialProfile? {
        if case .credential(let profile) = self { profile } else { nil }
    }

    var sshProfile: SSHProfile? {
        if case .ssh(let profile) = self { profile } else { nil }
    }
}

// Connections > Credential Profiles.
struct CredentialProfilesPage: View {
    @ObservedObject var model: ProfilesSettingsModel
    let presentError: @MainActor (_ title: String, _ message: String) -> Void

    @State private var selection: UUID?
    @State private var editor: ProfileEditorRoute?
    @State private var removal: SettingsRemoval?

    var body: some View {
        SettingsListPage(
            identifier: SettingsPage.credentialProfiles.pageIdentifier,
            note: String(localized: "Connections that use a profile sign in with its username and password. Edit it once to update them all.")
        ) {
            notice
        } content: {
            list
        } emptyState: {
            emptyState
        } bar: {
            bar
        }
        .sheet(item: $editor) { route in
            CredentialProfileEditorSheet(existingProfile: route.credentialProfile, allowsDeletion: false)
        }
        .settingsRemovalPrompt($removal)
        .onChange(of: model.credentialProfiles.map(\.id)) { ids in
            if let selection, !ids.contains(selection) { self.selection = nil }
        }
    }

    @ViewBuilder private var notice: some View {
        if model.unreadableProfileCount > 0, !model.credentialLoadFailed {
            NoticeLabel(ConnectionCountCopy.unreadableProfiles(model.unreadableProfileCount))
        }
    }

    private var list: some View {
        List(selection: $selection) {
            ForEach(model.credentialProfiles) { profile in
                ProfileListRow(name: profile.name, detail: profile.summary, usage: model.usageCount(for: profile.id))
                    .tag(profile.id)
                    .accessibilityIdentifier("credential-profile-row-\(profile.id.uuidString)")
            }
        }
        .accessibilityLabel(String(localized: "Credential Profiles"))
        .accessibilityIdentifier("credential-profiles-list")
        .settingsListCommands(
            selection: selection,
            onEdit: edit,
            onDuplicate: duplicate,
            removeTitle: String(localized: "Delete…"),
            onRemove: removeAction
        )
    }

    @ViewBuilder private var emptyState: some View {
        if model.credentialLoadFailed {
            UnavailableStateView(
                String(localized: "Credential Profiles Unavailable"),
                systemImage: "exclamationmark.triangle",
                description: Text("Credential profiles couldn't be read, so none are shown. TablePro won't save over them.")
            )
        } else if model.isLoaded, model.credentialProfiles.isEmpty {
            UnavailableStateView(
                String(localized: "No Credential Profiles"),
                systemImage: "person.badge.key",
                description: Text("Add one to share a username and password between connections.")
            )
            .accessibilityIdentifier("credential-profiles-empty")
        }
    }

    private var bar: some View {
        SettingsListBar(
            addLabel: String(localized: "Add Credential Profile…"),
            removeLabel: String(localized: "Delete…"),
            canAdd: !model.credentialLoadFailed,
            canRemove: selection != nil && !model.usageUnknown,
            addIdentifier: "add-credential-profile",
            removeIdentifier: "remove-credential-profile",
            onAdd: { editor = .newCredential },
            onRemove: removeSelection,
            actionsIdentifier: "credential-profile-actions",
            actions: {
                Button(String(localized: "Edit…")) { if let selection { edit(selection) } }
                    .disabled(selection == nil)
                Button(String(localized: "Duplicate")) { if let selection { duplicate(selection) } }
                    .disabled(selection == nil || model.credentialLoadFailed)
            }
        )
    }

    // Unknown usage means unknown consequences, so nothing is removed until the connections read again.
    private var removeAction: ((UUID) -> Void)? {
        model.usageUnknown ? nil : { requestRemoval($0) }
    }

    private func removeSelection() {
        if let selection { requestRemoval(selection) }
    }

    private func edit(_ id: UUID) {
        guard let profile = model.credentialProfiles.first(where: { $0.id == id }) else { return }
        editor = .credential(profile)
    }

    private func duplicate(_ id: UUID) {
        guard !model.duplicateCredentialProfile(id: id) else { return }
        ProfileListRow.report(ConnectionCountCopy.duplicateFailedTitle, ConnectionCountCopy.duplicateFailedMessage, to: presentError)
    }

    private func requestRemoval(_ id: UUID) {
        guard let profile = model.credentialProfiles.first(where: { $0.id == id }),
              let pending = model.pendingDeletion(of: .credential, id: id, name: profile.name) else { return }
        removal = ProfileListRow.removal(of: pending, in: model, presentError: presentError)
    }
}

// Connections > SSH Profiles.
struct SSHProfilesPage: View {
    @ObservedObject var model: ProfilesSettingsModel
    let presentError: @MainActor (_ title: String, _ message: String) -> Void

    @State private var selection: UUID?
    @State private var editor: ProfileEditorRoute?
    @State private var removal: SettingsRemoval?

    var body: some View {
        SettingsListPage(
            identifier: SettingsPage.sshProfiles.pageIdentifier,
            note: String(localized: "Connections that use an SSH profile tunnel through its server. Changes reach every connection that uses it.")
        ) {
            list
        } emptyState: {
            emptyState
        } bar: {
            bar
        }
        .sheet(item: $editor) { route in
            SSHProfileEditorView(existingProfile: route.sshProfile, allowsDeletion: false)
        }
        .settingsRemovalPrompt($removal)
        .onChange(of: model.sshProfiles.map(\.id)) { ids in
            if let selection, !ids.contains(selection) { self.selection = nil }
        }
    }

    private var list: some View {
        List(selection: $selection) {
            ForEach(model.sshProfiles) { profile in
                ProfileListRow(name: profile.name, detail: profile.address, usage: model.usageCount(for: profile.id))
                    .tag(profile.id)
                    .accessibilityIdentifier("ssh-profile-row-\(profile.id.uuidString)")
            }
        }
        .accessibilityLabel(String(localized: "SSH Profiles"))
        .accessibilityIdentifier("ssh-profiles-list")
        .settingsListCommands(
            selection: selection,
            onEdit: edit,
            onDuplicate: duplicate,
            removeTitle: String(localized: "Delete…"),
            onRemove: removeAction
        )
    }

    @ViewBuilder private var emptyState: some View {
        if model.sshLoadFailed {
            UnavailableStateView(
                String(localized: "SSH Profiles Unavailable"),
                systemImage: "exclamationmark.triangle",
                description: Text("SSH profiles couldn't be read, so none are shown. TablePro won't save over them.")
            )
        } else if model.isLoaded, model.sshProfiles.isEmpty {
            UnavailableStateView(
                String(localized: "No SSH Profiles"),
                systemImage: "network",
                description: Text("Add one to share an SSH server between connections.")
            )
            .accessibilityIdentifier("ssh-profiles-empty")
        }
    }

    private var bar: some View {
        SettingsListBar(
            addLabel: String(localized: "Add SSH Profile…"),
            removeLabel: String(localized: "Delete…"),
            canAdd: !model.sshLoadFailed,
            canRemove: selection != nil && !model.usageUnknown,
            addIdentifier: "add-ssh-profile",
            removeIdentifier: "remove-ssh-profile",
            onAdd: { editor = .newSSH },
            onRemove: removeSelection,
            actionsIdentifier: "ssh-profile-actions",
            actions: {
                Button(String(localized: "Edit…")) { if let selection { edit(selection) } }
                    .disabled(selection == nil)
                Button(String(localized: "Duplicate")) { if let selection { duplicate(selection) } }
                    .disabled(selection == nil || model.sshLoadFailed)
            }
        )
    }

    private var removeAction: ((UUID) -> Void)? {
        model.usageUnknown ? nil : { requestRemoval($0) }
    }

    private func removeSelection() {
        if let selection { requestRemoval(selection) }
    }

    private func edit(_ id: UUID) {
        guard let profile = model.sshProfiles.first(where: { $0.id == id }) else { return }
        editor = .ssh(profile)
    }

    private func duplicate(_ id: UUID) {
        guard !model.duplicateSSHProfile(id: id) else { return }
        ProfileListRow.report(ConnectionCountCopy.duplicateFailedTitle, ConnectionCountCopy.duplicateFailedMessage, to: presentError)
    }

    private func requestRemoval(_ id: UUID) {
        guard let profile = model.sshProfiles.first(where: { $0.id == id }),
              let pending = model.pendingDeletion(of: .ssh, id: id, name: profile.name) else { return }
        removal = ProfileListRow.removal(of: pending, in: model, presentError: presentError)
    }
}

struct ProfileListRow: View {
    let name: String
    let detail: String?
    let usage: Int?

    var body: some View {
        HStack {
            SettingsListRowLabel(title: name, detail: detail)
            Spacer(minLength: 8)
            if let usage {
                Text(verbatim: ConnectionCountCopy.usage(usage))
                    .foregroundStyle(.secondary)
            }
        }
    }

    @MainActor
    static func removal(
        of pending: PendingProfileDeletion,
        in model: ProfilesSettingsModel,
        presentError: @escaping @MainActor (_ title: String, _ message: String) -> Void
    ) -> SettingsRemoval {
        SettingsRemoval(title: pending.title, message: pending.message) {
            guard !model.delete(pending) else { return }
            report(ConnectionCountCopy.deleteFailedTitle, ConnectionCountCopy.deleteFailedMessage, to: presentError)
        }
    }

    // A turn later, so the error sheet does not race the confirmation alert that is still closing.
    @MainActor
    static func report(
        _ title: String,
        _ message: String,
        to presentError: @escaping @MainActor (_ title: String, _ message: String) -> Void
    ) {
        DispatchQueue.main.async {
            presentError(title, message)
        }
    }
}
