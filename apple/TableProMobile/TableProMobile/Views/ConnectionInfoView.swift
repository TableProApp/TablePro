import SwiftUI
import TableProConnectionLibrary
import TableProDatabase
import TableProModels
import TableProUIModels

struct ConnectionInfoView: View {
    @Environment(ConnectionCoordinator.self) private var coordinator
    @Environment(AppState.self) private var appState

    private var connection: DatabaseConnection { coordinator.connection }

    var body: some View {
        Form {
            Section {
                LabeledContent {
                    Text(connection.name.isEmpty ? connection.host : connection.name)
                } label: {
                    HStack(spacing: 8) {
                        DatabaseIconView(type: connection.type, iconName: connection.iconName, size: 18)
                            .frame(width: 28, height: 28)
                            .background(DatabaseIconView.color(for: connection.type).opacity(0.12))
                            .clipShape(RoundedRectangle(cornerRadius: 6))
                            .accessibilityHidden(true)
                        Text("Name")
                    }
                }
                LabeledContent("Type", value: connection.type.mobileDisplayName)
                if let badge = SafeModeBadge(level: connection.safeModeLevel, proof: .current) {
                    LabeledContent {
                        Label {
                            Text(badge.title)
                        } icon: {
                            Image(systemName: badge.symbolName)
                                .foregroundStyle(badge.tint == .blocked ? Color.red : Color.orange)
                        }
                    } label: {
                        Text("Safe Mode")
                        Text(connection.safeModeLevel.presentation.detail)
                    }
                }
            }

            switch ConnectionInfoContent.section(for: connection, fileURL: databaseFileURL) {
            case .server:
                serverSection
                if connection.sshEnabled, let ssh = connection.sshConfigurationForDialing {
                    sshSection(ssh)
                }
            case .file(let file):
                fileSection(file)
            case .account(let account):
                accountSection(account)
            }

            statsSection
        }
    }

    @ViewBuilder
    private var serverSection: some View {
        Section("Server") {
            LabeledContent("Host") {
                Text(verbatim: "\(connection.host):\(connection.port)")
                    .textSelection(.enabled)
            }
            if !connection.username.isEmpty {
                LabeledContent("Username") {
                    Text(connection.username).textSelection(.enabled)
                }
            }
            HStack {
                Text("SSL")
                Spacer()
                if connection.sslEnabled {
                    Image(systemName: "checkmark")
                        .foregroundStyle(.green)
                        .font(.subheadline.weight(.semibold))
                        .accessibilityLabel(Text("Enabled"))
                } else {
                    Text("Off")
                        .foregroundStyle(.secondary)
                }
            }
            if !activeDatabaseLabel.isEmpty {
                LabeledContent(
                    coordinator.activeDatabase.isEmpty
                        ? String(localized: "Default DB")
                        : String(localized: "Active DB"),
                    value: activeDatabaseLabel
                )
            }
            if coordinator.supportsSchemas, !coordinator.activeSchema.isEmpty {
                LabeledContent("Schema", value: coordinator.activeSchema)
            }
        }
    }

    @ViewBuilder
    private func accountSection(_ account: ConnectionAccountDetail) -> some View {
        Section("Account") {
            if let accountId = account.accountId {
                LabeledContent("Account ID") {
                    Text(verbatim: accountId)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                }
            }
            if !activeDatabaseLabel.isEmpty {
                LabeledContent("Database") {
                    Text(verbatim: activeDatabaseLabel)
                        .textSelection(.enabled)
                }
            }
        }
    }

    private var activeDatabaseLabel: String {
        if !coordinator.activeDatabase.isEmpty { return coordinator.activeDatabase }
        return connection.database
    }

    @ViewBuilder
    private func sshSection(_ ssh: SSHConfiguration) -> some View {
        Section("SSH Tunnel") {
            LabeledContent("SSH Host") {
                Text(verbatim: "\(ssh.host):\(ssh.resolvedPort)")
                    .textSelection(.enabled)
            }
            LabeledContent("SSH Username", value: ssh.username)
            LabeledContent("Auth", value: authLabel(ssh.authMethod.onDevice))
        }
    }

    private func authLabel(_ method: SSHConfiguration.SSHAuthMethod) -> String {
        switch method {
        case .password: String(localized: "Password")
        case .privateKey, .sshAgent: String(localized: "Private Key")
        case .keyboardInteractive: String(localized: "Keyboard Interactive")
        case .none: String(localized: "None")
        }
    }

    private var databaseFileURL: URL? {
        guard !connection.isSample else { return nil }
        return appState.localDatabaseFiles.location(forStoredPath: connection.database).fileURL
    }

    @ViewBuilder
    private func fileSection(_ file: ConnectionFileDetail) -> some View {
        Section("File") {
            LabeledContent("Name", value: file.name)
            if let path = file.path {
                LabeledContent("Path") {
                    Text(path)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .lineLimit(2)
                        .truncationMode(.middle)
                }
            }
        }
    }

    @ViewBuilder
    private var statsSection: some View {
        Section("Stats") {
            LabeledContent(coordinator.objectNoun.plural, value: "\(coordinator.tables.count)")
            if coordinator.supportsDatabaseSwitching, !coordinator.databases.isEmpty {
                LabeledContent("Databases", value: "\(coordinator.databases.count)")
            }
            if coordinator.supportsSchemas, !coordinator.schemas.isEmpty {
                LabeledContent("Schemas", value: "\(coordinator.schemas.count)")
            }
            statusRow
        }
    }

    // Connected and not connected carry no mark; the rest name their cause to VoiceOver.
    private var statusRow: some View {
        let status = coordinator.displayStatus
        let presentation = ConnectionStatusPresentation(status)
        return LabeledContent {
            if presentation.isBusy {
                HStack(spacing: 6) {
                    ProgressView()
                        .controlSize(.small)
                    Text(presentation.title ?? "")
                }
            } else if let title = presentation.title, let symbol = presentation.symbol?.systemName {
                Label(title, systemImage: symbol)
                    .foregroundStyle(presentation.tint.color)
            } else {
                Text(status.restingTitle ?? "")
            }
        } label: {
            Text("Status")
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text("Status"))
        .accessibilityValue(Text(presentation.help ?? status.restingTitle ?? ""))
    }
}
