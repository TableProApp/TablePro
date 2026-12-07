//
//  SSHAndProxiesSSHRows.swift
//  TablePro
//

import SwiftUI
import TableProSSHConfig
import TableProSSHTransport

struct SSHAndProxiesSSHRow: View {
    let row: BuiltInRow
    @ObservedObject var store: ConnectionEditorStore

    private var editorRow: EditorRow { .builtIn(row) }

    var body: some View {
        switch row {
        case .sshProfileMissing:
            SSHAndProxiesMissingProfileRow(store: store)
        case .sshConfigHost:
            SSHAndProxiesPicker(String(localized: "Config Host"), selection: store.sshConfigHostBinding, row: editorRow, store: store) {
                Text(String(localized: "Manual")).tag("")
                ForEach(store.context.sshConfigEntries) { entry in
                    Text(verbatim: entry.displayName).tag(entry.host)
                }
            }
        case .sshHost:
            EditorTextRow(
                String(localized: "Host"),
                text: store.binding(\.ssh.host),
                prompt: "ssh.example.com",
                row: editorRow,
                store: store
            )
        case .sshPort:
            EditorTextRow(String(localized: "Port"), text: store.binding(\.ssh.port), prompt: "22", row: editorRow, store: store)
        case .sshUsername:
            EditorTextRow(
                String(localized: "Username"),
                text: store.binding(\.ssh.username),
                prompt: "admin",
                row: editorRow,
                store: store
            )
        case .sshAuthMethod:
            SSHAndProxiesPicker(String(localized: "Method"), selection: store.binding(\.ssh.authMethod), row: editorRow, store: store) {
                ForEach(SSHAuthMethod.allCases) { method in
                    Text(method.displayName).tag(method)
                }
            }
        case .sshPassword:
            EditorRevealableSecureRow(
                String(localized: "Password"),
                text: store.binding(\.ssh.password),
                kind: .password,
                requiresAuthentication: store.draft.ssh.savedSecrets.contains(.password),
                row: editorRow,
                store: store
            )
        case .sshAgentSocket:
            agentSocketRows
        case .sshIdentityFile:
            EditorPathRow(
                String(localized: "Identity File"),
                path: store.binding(\.ssh.privateKeyPath),
                prompt: "~/.ssh/id_ed25519.pub",
                row: editorRow,
                store: store
            ) {
                await TransportFilePanel.chooseSSHKey(message: String(localized: "Choose a public key file"), store: store)
            }
        case .sshKeyFile:
            EditorPathRow(
                String(localized: "Key File"),
                path: store.binding(\.ssh.privateKeyPath),
                prompt: "~/.ssh/id_ed25519",
                row: editorRow,
                store: store
            ) {
                await TransportFilePanel.chooseSSHKey(message: String(localized: "Choose a private key file"), store: store)
            }
        case .sshKeyPassphrase:
            EditorRevealableSecureRow(
                String(localized: "Passphrase"),
                text: store.binding(\.ssh.keyPassphrase),
                kind: .passphrase,
                requiresAuthentication: store.draft.ssh.savedSecrets.contains(.keyPassphrase),
                prompt: String(localized: "Required only for an encrypted key"),
                row: editorRow,
                store: store
            )
        case .sshNoAuthenticationNote:
            Text(String(
                localized: "No credentials are sent. Use this when the server handles authentication itself, such as a Tailscale SSH host."
            ))
            .foregroundStyle(.secondary)
            .accessibilityIdentifier(editorRow.accessibilityIdentifier)
        case .sshTOTPMode:
            SSHAndProxiesPicker(String(localized: "TOTP"), selection: store.binding(\.ssh.totpMode), row: editorRow, store: store) {
                ForEach(TOTPMode.allCases) { mode in
                    Text(mode.displayName).tag(mode)
                }
            }
        case .sshTOTPSecret:
            EditorRevealableSecureRow(
                String(localized: "TOTP Secret"),
                text: store.binding(\.ssh.totpSecret),
                kind: .secret,
                requiresAuthentication: store.draft.ssh.savedSecrets.contains(.totpSecret),
                subtitle: String(localized: "Base32-encoded secret from your authenticator setup"),
                row: editorRow,
                store: store
            )
        case .sshTOTPAlgorithm:
            SSHAndProxiesPicker(String(localized: "Algorithm"), selection: store.binding(\.ssh.totpAlgorithm), row: editorRow, store: store) {
                ForEach(TOTPAlgorithm.allCases) { algorithm in
                    Text(verbatim: algorithm.rawValue).tag(algorithm)
                }
            }
        case .sshTOTPDigits:
            SSHAndProxiesPicker(String(localized: "Digits"), selection: store.binding(\.ssh.totpDigits), row: editorRow, store: store) {
                SettingsChoiceItems([6, 8], including: store.draft.ssh.totpDigits) { digits in
                    Text(verbatim: SettingsFormat.identifier(digits))
                }
            }
        case .sshTOTPPeriod:
            SSHAndProxiesPicker(String(localized: "Period"), selection: store.binding(\.ssh.totpPeriod), row: editorRow, store: store) {
                SettingsChoiceItems([30, 60], including: store.draft.ssh.totpPeriod) { seconds in
                    Text(verbatim: SettingsFormat.duration(seconds: seconds))
                }
            }
        default:
            EmptyView()
        }
    }

    @ViewBuilder
    private var agentSocketRows: some View {
        let option = store.draft.ssh.agentSocketOption
        SSHAndProxiesPicker(
            String(localized: "Agent Socket"),
            selection: store.binding(\.ssh.agentSocketOption),
            row: editorRow,
            store: store,
            subtitle: option.explanation
        ) {
            ForEach(SSHAgentSocketOption.allCases) { option in
                Text(option.displayName).tag(option)
            }
        }
        if option == .custom {
            TextField(
                String(localized: "Path"),
                text: store.tracking(store.binding(\.ssh.customAgentSocketPath), row: editorRow),
                prompt: Text(verbatim: "/path/to/agent.sock")
            )
            .autocorrectionDisabled()
            .accessibilityIdentifier("\(editorRow.accessibilityIdentifier)-path")
        }
    }
}

struct SSHAndProxiesPicker<Value: Hashable, Content: View>: View {
    private let title: String
    @Binding private var selection: Value
    private let row: EditorRow
    @ObservedObject private var store: ConnectionEditorStore
    private let subtitle: String?
    private let content: Content

    init(
        _ title: String,
        selection: Binding<Value>,
        row: EditorRow,
        store: ConnectionEditorStore,
        subtitle: String? = nil,
        @ViewBuilder content: () -> Content
    ) {
        self.title = title
        _selection = selection
        self.row = row
        self.store = store
        self.subtitle = subtitle
        self.content = content()
    }

    var body: some View {
        Picker(selection: store.tracking($selection, row: row)) {
            content
        } label: {
            EditorRowLabel(title, row: row, store: store, subtitle: subtitle)
        }
        .accessibilityIdentifier(row.accessibilityIdentifier)
        .editorRowFocus(row, store: store)
    }
}

// Profile commands are pop-up items, the same ones in the same order as General's Credentials, so typing a host
// never adds a button.
struct SSHAndProxiesProfileRows: View {
    @ObservedObject var store: ConnectionEditorStore

    @State private var pickerGeneration = 0

    private enum Choice: Hashable {
        case profile(UUID?)
        case saveAsProfile
        case editProfile
        case newProfile
        case manageProfiles
    }

    private let row = EditorRow.builtIn(.sshProfile)

    var body: some View {
        Picker(selection: choice) {
            Text(String(localized: "Inline Configuration")).tag(Choice.profile(nil))
            // A selection with no matching item reads as nothing chosen, so a profile this Mac lacks gets one.
            if store.sshProfileIsUnresolved, let missingId = store.draft.ssh.profileId {
                Text(String(localized: "Missing Profile")).tag(Choice.profile(missingId))
            }
            if !store.context.sshProfiles.isEmpty {
                Divider()
                ForEach(store.context.sshProfiles) { profile in
                    Text(verbatim: "\(profile.name) (\(profile.address))").tag(Choice.profile(profile.id))
                }
            }
            Divider()
            if store.canSaveSSHAsProfile {
                Text(String(localized: "Save These as a Profile…")).tag(Choice.saveAsProfile)
            }
            if store.selectedSSHProfile != nil {
                Text(String(localized: "Edit Profile…")).tag(Choice.editProfile)
            }
            Text(String(localized: "New Profile…")).tag(Choice.newProfile)
            Text(String(localized: "Manage Profiles…")).tag(Choice.manageProfiles)
        } label: {
            EditorRowLabel(String(localized: "SSH Profile"), row: row, store: store)
        }
        .id(pickerGeneration)
        .accessibilityIdentifier(row.accessibilityIdentifier)
        .editorRowFocus(row, store: store)

        if let profile = store.selectedSSHProfile {
            LabeledContent(String(localized: "Server")) {
                Text(verbatim: Self.endpoint(of: profile))
                    .textSelection(.enabled)
            }
            LabeledContent(String(localized: "Authentication")) {
                Text(profile.authMethod.displayName)
            }
            if !profile.privateKeyPath.isEmpty {
                LabeledContent(profile.authMethod == .sshAgent ? String(localized: "Identity File") : String(localized: "Key File")) {
                    Text(verbatim: profile.privateKeyPath)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(profile.privateKeyPath)
                }
            }
            if !profile.jumpHosts.isEmpty {
                LabeledContent(String(localized: "Jump Hosts")) {
                    Text(profile.jumpHosts.count, format: .number)
                }
            }
        }
    }

    // A command item leaves the selection where it was; the new identity redraws the pop-up on it.
    private var choice: Binding<Choice> {
        Binding(
            get: { .profile(store.draft.ssh.profileId) },
            set: { newValue in
                switch newValue {
                case .profile(let id):
                    guard id != store.draft.ssh.profileId else { return }
                    store.noteEdited(row)
                    store.selectSSHProfile(id)
                case .saveAsProfile:
                    pickerGeneration += 1
                    store.presentSaveSSHAsProfile()
                case .editProfile:
                    pickerGeneration += 1
                    store.presentSSHProfileEditing()
                case .newProfile:
                    pickerGeneration += 1
                    store.presentSSHProfileCreation()
                case .manageProfiles:
                    pickerGeneration += 1
                    WindowOpener.shared.openSettings(SettingsLocation(page: .sshProfiles))
                }
            }
        )
    }

    private static func endpoint(of profile: SSHProfile) -> String {
        let user = profile.username.trimmingCharacters(in: .whitespaces)
        let hostAndPort = "\(profile.host):\(profile.port ?? 22)"
        return user.isEmpty ? hostAndPort : "\(user)@\(hostAndPort)"
    }
}

private struct SSHAndProxiesMissingProfileRow: View {
    @ObservedObject var store: ConnectionEditorStore

    private let row = EditorRow.builtIn(.sshProfileMissing)

    // Shown at once, unlike an edit issue: the link points nowhere until it is replaced or the profile returns.
    private var message: String {
        store.context.sshProfilesLoadFailed
            ? String(localized: "TablePro could not read the SSH profiles on this Mac.")
            : String(localized: "The SSH profile this connection uses isn't on this Mac.")
    }

    var body: some View {
        LabeledContent {
            Button(String(localized: "Switch to Inline Configuration")) {
                store.switchSSHProfileToInline()
            }
            .accessibilityIdentifier(row.accessibilityIdentifier)
        } label: {
            NoticeLabel(message, severity: .warning)
        }
        .editorRowFocus(row, store: store)
    }
}
