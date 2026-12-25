//
//  DeeplinkImportSheet.swift
//  TablePro
//

import SwiftUI
import TableProConnectionLibrary
import TableProImport
import TableProSSHConfig

struct DeeplinkImportSheet: View {
    let bundle: ConnectionBundle
    let onCancel: () -> Void
    let onFinished: (ImportOutcome) -> Void

    @State private var editableName: String
    @State private var analyzedRow: ConnectionRow?
    @State private var libraryError: String?
    @State private var isImporting = false

    init(bundle: ConnectionBundle, onCancel: @escaping () -> Void, onFinished: @escaping (ImportOutcome) -> Void) {
        self.bundle = bundle
        self.onCancel = onCancel
        self.onFinished = onFinished
        _editableName = State(initialValue: bundle.connections.first?.settings.name ?? "")
    }

    private var entry: BundleConnection? {
        bundle.connections.first
    }

    private var trimmedName: String {
        editableName.trimmingCharacters(in: .whitespaces)
    }

    // What runs and where it connects come first: a link is someone else's text, so it is read before it is added.
    var body: some View {
        DialogScaffold(
            String(localized: "Add Connection from Link?"),
            lead: String(
                format: String(localized: "A link asks to add “%@”. Check where it connects before you add it."),
                LoadableExtensionPrompt.singleLine(entry?.settings.name ?? "")
            )
        ) {
            if let entry {
                form(for: entry)
            }
        } actions: {
            DialogButtons(
                primary: DialogAction(
                    analyzedRow?.duplicate == nil ? String(localized: "Add Connection") : String(localized: "Add as Copy"),
                    isEnabled: entry != nil && !trimmedName.isEmpty && libraryError == nil && !isImporting,
                    identifier: "deeplink-import-add"
                ) { isImporting = true },
                cancel: DialogAction(String(localized: "Cancel"), isEnabled: !isImporting, identifier: "deeplink-import-cancel") {
                    onCancel()
                }
            )
        }
        .fittedSheet(minWidth: 420, idealWidth: 480, minHeight: 360, idealHeight: 560)
        .task { await analyze() }
        .task(id: isImporting) {
            guard isImporting else { return }
            await performImport()
            isImporting = false
        }
    }

    private func form(for entry: BundleConnection) -> some View {
        let connection = entry.settings
        return Form {
            Section(String(localized: "Connection")) {
                TextField(String(localized: "Name"), text: $editableName)

                LabeledContent(String(localized: "Type")) {
                    Text(DatabaseType(rawValue: connection.type).displayName)
                        .foregroundStyle(.secondary)
                }

                if let socketPath = Self.socketPath(connection) {
                    LabeledContent(String(localized: "Socket")) {
                        Text(socketPath)
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    }
                } else {
                    LabeledContent(String(localized: "Host")) {
                        Text(Self.hostDisplay(connection))
                            .foregroundStyle(.secondary)
                    }
                }

                if !connection.database.isEmpty {
                    LabeledContent(String(localized: "Database")) {
                        Text(connection.database)
                            .foregroundStyle(.secondary)
                    }
                }

                if !connection.username.isEmpty {
                    LabeledContent(String(localized: "Username")) {
                        Text(connection.username)
                            .foregroundStyle(.secondary)
                    }
                }
            }

            startupCommandsSection(connection)

            if let ssh = connection.sshConfig {
                sshSection(ssh)
            }

            if let ssl = connection.sslConfig {
                Section("SSL") {
                    LabeledContent(String(localized: "Mode")) {
                        Text(ssl.mode)
                            .foregroundStyle(.secondary)
                    }
                }
            }

            metadataSection(entry)

            optionsSection(connection)

            noticesSection
        }
        .formStyle(.grouped)
    }

    private static func socketPath(_ connection: ExportableConnection) -> String? {
        let type = DatabaseType(rawValue: connection.type)
        guard connection.sshConfig == nil, type.supportsLocalSocket,
              let path = MySQLLocalSocket.path(in: connection.additionalFields ?? [:])
        else { return nil }
        return LocalSocketEndpoint(path: path, port: connection.port, type: type).socketFile
    }

    private static func hostDisplay(_ connection: ExportableConnection) -> String {
        connection.port > 0 ? "\(connection.host):\(connection.port)" : connection.host
    }

    private static func formatSSHHost(_ ssh: ExportableSSHConfig) -> String {
        if let port = ssh.port, port != 22 {
            return "\(ssh.host):\(port)"
        }
        return ssh.host
    }

    private static func formatJumpHosts(_ ssh: ExportableSSHConfig) -> String? {
        let hops = (ssh.jumpHosts ?? []).filter { !$0.host.isEmpty }
        guard !hops.isEmpty else { return nil }
        return hops
            .map { hop in
                let port = hop.port ?? 22
                return hop.username.isEmpty ? "\(hop.host):\(port)" : "\(hop.username)@\(hop.host):\(port)"
            }
            .joined(separator: ", ")
    }

    // In the connection editor's words, and with the method the import would save.
    static func sshRows(_ ssh: ExportableSSHConfig) -> [(label: String, value: String)] {
        var rows = [(label: String(localized: "Host"), value: formatSSHHost(ssh))]
        if !ssh.username.isEmpty {
            rows.append((String(localized: "Username"), ssh.username))
        }
        rows.append((String(localized: "Authentication"), SSHAuthMethod(carrying: ssh.authMethod).displayName))
        if let jumpHosts = formatJumpHosts(ssh) {
            rows.append((String(localized: "Jump Hosts"), jumpHosts))
        }
        return rows
    }

    private func sshSection(_ ssh: ExportableSSHConfig) -> some View {
        Section("SSH") {
            ForEach(Self.sshRows(ssh), id: \.label) { row in
                LabeledContent(row.label) {
                    Text(row.value)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    @ViewBuilder
    private func startupCommandsSection(_ connection: ExportableConnection) -> some View {
        if let startupCommands = connection.startupCommands,
           !startupCommands.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            Section {
                NoticeLabel(String(localized: "This connection runs SQL every time it connects, using your credentials."))
                    .font(.callout)

                CodeWell(startupCommands, textStyle: .caption1)
            } header: {
                Text("Startup SQL")
            }
        }
    }

    @ViewBuilder
    private func optionsSection(_ connection: ExportableConnection) -> some View {
        let shownAsSocket = Self.socketPath(connection) != nil
        let fields = (connection.additionalFields ?? [:]).filter { !shownAsSocket || $0.key != MySQLLocalSocket.fieldKey }
        if !fields.isEmpty {
            // In the words the connection form uses, as the Team Library approval names them.
            let traits = SyncApprovalLookup.live.traits(connection.type)
            Section(String(localized: "Driver Options")) {
                ForEach(fields.keys.sorted(), id: \.self) { key in
                    LabeledContent(SyncApprovalPresentation.driverLabel(key, traits: traits)) {
                        Text(fields[key] ?? "")
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func metadataSection(_ entry: BundleConnection) -> some View {
        let color = Self.displayColor(entry.settings.color)
        let customSymbol = LibraryGlyph.customSymbol(entry.settings.iconName)
        let groupPath = bundle.groupChain(entry.groupRef).map(\.name)
        if color != nil || customSymbol != nil || !entry.tagNames.isEmpty || !groupPath.isEmpty {
            Section {
                if let color {
                    LabeledContent(String(localized: "Color")) {
                        Text(color.displayName)
                            .foregroundStyle(.secondary)
                    }
                }
                if let customSymbol {
                    LabeledContent(String(localized: "Icon")) {
                        Image(systemName: customSymbol)
                            .foregroundStyle(.secondary)
                            .accessibilityLabel(LibrarySymbolCatalog.symbol(named: customSymbol)?.title ?? customSymbol)
                    }
                }
                if !entry.tagNames.isEmpty {
                    LabeledContent(entry.tagNames.count == 1 ? String(localized: "Tag") : String(localized: "Tags")) {
                        Text(ListFormatter.localizedString(byJoining: entry.tagNames)).foregroundStyle(.secondary)
                    }
                }
                if !groupPath.isEmpty {
                    LabeledContent(String(localized: "Group")) {
                        Text(groupPath.joined(separator: " / ")).foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    private static func displayColor(_ raw: String?) -> ConnectionColor? {
        guard let raw, let color = ConnectionColor(rawValue: raw), color != ConnectionColor.none else { return nil }
        return color
    }

    @ViewBuilder
    private var noticesSection: some View {
        let notices = Self.notices(for: analyzedRow, libraryError: libraryError)
        if !notices.isEmpty {
            Section {
                ForEach(notices, id: \.self) { notice in
                    NoticeLabel(notice, severity: libraryError == nil ? .warning : .error)
                        .font(.callout)
                }
            }
        }
    }

    static func notices(for row: ConnectionRow?, libraryError: String?) -> [String] {
        if let libraryError {
            return [libraryError]
        }
        guard let row else { return [] }
        var notices: [String] = []
        if let duplicate = row.duplicate {
            notices.append(String(format: String(localized: "A connection to this server is already saved as “%@”."), duplicate.name))
        }
        return notices + ImportConnectionRowView.notes(for: row)
    }

    private func analyze() async {
        guard analyzedRow == nil, libraryError == nil else { return }
        do {
            let preview = try await ImportReviewLoader.preview(of: CollectedImport(bundle: bundle, source: .link))
            analyzedRow = preview.connections.first
        } catch {
            libraryError = ImportReviewLoader.message(for: error)
        }
    }

    private func performImport() async {
        guard let entry, !trimmedName.isEmpty else { return }
        var settings = entry.settings
        settings.name = trimmedName
        let edited = bundle.replacingSettings(settings, of: entry.ref)
        do {
            let preview = try await ImportReviewLoader.preview(of: CollectedImport(bundle: edited, source: .link))
            guard !Task.isCancelled else { return }
            let review = ImportReview(preview: preview)
            for row in preview.connections {
                review.setSelected(true, row)
            }
            // The parser drops a link's tunnel command; its startup SQL is shown in this sheet before Add.
            let outcome = await review.commit(keepingCommands: true)
            onFinished(outcome)
        } catch {
            libraryError = ImportReviewLoader.message(for: error)
        }
    }
}
