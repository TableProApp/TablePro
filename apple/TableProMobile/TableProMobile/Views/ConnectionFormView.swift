import SwiftUI
import TableProConnectionLibrary
import TableProDatabase
import TableProModels
import TableProPluginKit
import TableProSSHTransport
import UniformTypeIdentifiers

struct ConnectionFormView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(AppState.self) private var appState

    @State private var viewModel: ConnectionFormViewModel
    @State private var activeFilePicker: ActiveFilePicker?
    @State private var pendingFilePicker: ActiveFilePicker?
    @State private var showNewDatabaseAlert = false
    @State private var hapticSuccess = false
    @State private var hapticError = false
    @State private var pasteTarget: CertificateRole?
    @State private var showPKCS12Password = false
    @State private var pastingServiceAccountKey = false
    @State private var pushedJumpHostId: UUID?
    @State private var chosenEngine: [DatabaseType] = []
    @State private var reconnectingConnectionName: String?
    // Held by the form, so going back to the picker shows the list it already fetched.
    @State private var cloudflareD1Databases = CloudflareD1DatabaseList()
    @State private var failedSaves = 0

    var onSaved: (UUID) -> Void

    enum ActiveFilePicker: Identifiable, Hashable {
        case sqliteDatabase
        case duckdbDatabase
        case sshKey
        case certificate(CertificateRole)
        case pkcs12
        case serviceAccountKey
        var id: Int { hashValue }
    }

    // The rows whose section footer says why a save failed, to scroll to from further down the form.
    private enum FormAnchor: Hashable {
        case connection
        case databaseFile
    }

    init(editing connection: DatabaseConnection? = nil, onSaved: @escaping (UUID) -> Void) {
        _viewModel = State(wrappedValue: ConnectionFormViewModel(editing: connection))
        self.onSaved = onSaved
    }

    private var showFilePicker: Binding<Bool> {
        Binding(
            get: { activeFilePicker != nil },
            set: { if !$0 { activeFilePicker = nil } }
        )
    }

    private func present(_ picker: ActiveFilePicker) {
        pendingFilePicker = picker
        activeFilePicker = picker
    }

    // A new connection starts on the engine step and pushes the form, so the form page shows Back and Save and Cancel
    // stays on the step, as the HIG asks of a multi-step sheet. An edit opens on the form.
    private var enginePath: Binding<[DatabaseType]> {
        Binding(
            get: { chosenEngine },
            set: { path in
                if let engine = path.last, engine != viewModel.type {
                    viewModel.type = engine
                }
                chosenEngine = path
            }
        )
    }

    var body: some View {
        @Bindable var viewModel = viewModel
        return NavigationStack(path: enginePath) {
            if viewModel.isEditing {
                formPage(viewModel: viewModel)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            DiscardChangesCancelButton(hasChanges: viewModel.hasChanges) { dismiss() }
                        }
                    }
            } else {
                ConnectionEngineStep()
                    .navigationTitle("New Connection")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            DiscardChangesCancelButton(hasChanges: viewModel.hasChanges) { dismiss() }
                        }
                    }
                    .navigationDestination(for: DatabaseType.self) { _ in
                        formPage(viewModel: viewModel)
                    }
            }
        }
        .interactiveDismissDisabled(viewModel.hasChanges)
        .holdsScene(withUnsavedChanges: viewModel.hasChanges)
        .task {
            viewModel.loadCertificateSummaries()
            await viewModel.loadStoredCredentials(secureStore: appState.secureStore)
        }
        .task(id: viewModel.iam.identityCenter.request) {
            await viewModel.runIdentityCenterRequest()
        }
        // On the stack, not a page: the SSH and SSL pages pick files and paste keys while the form sits below them.
        .fileImporter(
            isPresented: showFilePicker,
            allowedContentTypes: contentTypes(for: activeFilePicker),
            allowsMultipleSelection: false
        ) { result in
            let picker = pendingFilePicker
            pendingFilePicker = nil
            switch picker {
            case .sqliteDatabase: viewModel.handleSQLiteFilePicker(result)
            case .duckdbDatabase: viewModel.handleDuckDBFilePicker(result)
            case .sshKey: viewModel.handleSSHKeyFilePicker(result)
            case .certificate(let role): viewModel.importCertificateFile(result, role: role)
            case .pkcs12:
                viewModel.stagePKCS12(result)
                showPKCS12Password = viewModel.pendingPKCS12 != nil
            case .serviceAccountKey: viewModel.importServiceAccountKeyFile(result)
            case nil: break
            }
        }
        .sheet(item: $pasteTarget) { role in
            CertificatePasteSheet(viewModel: viewModel, role: role)
        }
        .sheet(isPresented: $pastingServiceAccountKey) {
            ServiceAccountKeyPasteSheet(viewModel: viewModel)
        }
        .alert("Certificate Password", isPresented: $showPKCS12Password) {
            SecureField("Password", text: $viewModel.pkcs12Password)
            Button("Import") { viewModel.importPKCS12() }
            Button("Cancel", role: .cancel) { viewModel.cancelPKCS12() }
        } message: {
            Text("Enter the password used when the certificate file was exported.")
        }
        .alert("New Database", isPresented: $showNewDatabaseAlert) {
            TextField("Database name", text: $viewModel.newDatabaseName)
            Button("Create") { viewModel.createNewDatabase() }
            Button("Cancel", role: .cancel) { viewModel.newDatabaseName = "" }
        } message: {
            Text("Enter a name for the new database file.")
        }
        .libraryWriteFailureAlert(
            viewModel.saveFailure,
            onDismiss: viewModel.dismissSaveFailure,
            closeForm: { dismiss() }
        )
        // A failure stands in a footer, which VoiceOver does not read on its own as it read an alert.
        .onChange(of: viewModel.sectionFailures) { old, new in
            guard let failure = new.first(where: { !old.contains($0) }) else { return }
            AccessibilityNotification.Announcement(failure).post()
        }
        .sensoryFeedback(.success, trigger: hapticSuccess)
        .sensoryFeedback(.error, trigger: hapticError)
        // On the stack, not the form: pushing a page would count as the form leaving.
        .connectionPrompts(viewModel.prompts)
    }

    private func formPage(viewModel: ConnectionFormViewModel) -> some View {
        ScrollViewReader { proxy in
            form(viewModel: viewModel)
                .onChange(of: failedSaves) {
                    guard let anchor = failedSaveAnchor else { return }
                    withAnimation { proxy.scrollTo(anchor, anchor: .center) }
                }
        }
    }

    private var failedSaveAnchor: FormAnchor? {
        if viewModel.credentialError != nil { return .connection }
        return viewModel.fileError == nil ? nil : .databaseFile
    }

    private func form(viewModel: ConnectionFormViewModel) -> some View {
        Form {
            connectionSection(viewModel: viewModel)

            if viewModel.type == .sqlite {
                sqliteSection(viewModel: viewModel)
            } else if viewModel.type == .duckdb {
                duckDBSection(viewModel: viewModel)
            } else if viewModel.type == .cloudflareD1 {
                cloudflareD1Sections(viewModel: viewModel)
            } else {
                serverSection(viewModel: viewModel)
            }

            if viewModel.type == .oracle {
                oracleSection(viewModel: viewModel)
            }

            if viewModel.type == .mongodb {
                mongoSection(viewModel: viewModel)
            }

            pagesSection(viewModel: viewModel)
            organizationSection(viewModel: viewModel)
        }
        .scrollDismissesKeyboard(.interactively)
        .bottomSafeAreaBar {
            if !MacOnlyConnection.isMacOnly(type: viewModel.type), viewModel.duckDBConnectionTypeRefusal == nil {
                ConnectionTestBar(viewModel: viewModel) {
                    Task { await handleTest() }
                }
            }
        }
        .navigationTitle(formTitle(viewModel: viewModel))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                ConfirmButton(title: "Save", action: handleSave)
                    .disabled(!viewModel.canSave || viewModel.isSaving)
                    .confirmationDialog(
                        String(localized: "Reconnect and Roll Back?"),
                        isPresented: confirmingReconnect,
                        titleVisibility: .visible,
                        presenting: reconnectingConnectionName
                    ) { _ in
                        Button(String(localized: "Save and Reconnect"), role: .destructive) { save() }
                        Button(String(localized: "Cancel"), role: .cancel) {}
                    } message: { name in
                        Text(OpenTransactionWarning.reconnectingOnSave(connectionName: name))
                    }
            }
        }
    }

    private func formTitle(viewModel: ConnectionFormViewModel) -> String {
        viewModel.isEditing ? String(localized: "Edit Connection") : viewModel.type.mobileDisplayName
    }

    // MARK: - Pages

    // SSL, the tunnel and Safe Mode each get a page, so the form itself holds only what every connection needs.
    @ViewBuilder
    private func pagesSection(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        Section {
            if viewModel.hasNetworkTransport {
                NavigationLink {
                    Form {
                        sslSections(viewModel: viewModel)
                    }
                    .scrollDismissesKeyboard(.interactively)
                    .navigationTitle("SSL/TLS")
                    .navigationBarTitleDisplayMode(.inline)
                } label: {
                    LabeledContent("SSL/TLS") {
                        Text((viewModel.effectiveSSLMode ?? .disable).title)
                    }
                }
                NavigationLink {
                    Form {
                        sshSection(viewModel: viewModel)
                    }
                    .scrollDismissesKeyboard(.interactively)
                    .navigationTitle("SSH Tunnel")
                    .navigationBarTitleDisplayMode(.inline)
                    .navigationDestination(item: $pushedJumpHostId) { hopId in
                        JumpHostEditorView(viewModel: viewModel, hopId: hopId)
                    }
                } label: {
                    LabeledContent("SSH Tunnel") {
                        Text(viewModel.sshEnabled ? String(localized: "On") : String(localized: "Off"))
                    }
                }
            }
            SafeModeRow(title: "Safe Mode", level: $viewModel.safeModeLevel)
        }
    }

    @ViewBuilder
    private func sslSections(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        if viewModel.type == .oracle || viewModel.type == .mssql {
            Section {
                if viewModel.type == .oracle {
                    Picker(String(localized: "SSL Mode"), selection: $viewModel.oracleSSLMode) {
                        ForEach(SSLModeChoice.oracleChoices(offersVerifyCa: viewModel.offersOracleVerifyCa), id: \.self) {
                            Text($0.title).tag($0)
                        }
                    }
                } else {
                    // No verify modes to choose: this form collects no CA file for FreeTDS. A synced one shows as it is.
                    Picker(String(localized: "SSL Mode"), selection: $viewModel.mssqlSSLMode) {
                        ForEach(SSLModeChoice.mssqlChoices(storedVerifyMode: viewModel.storedMSSQLVerifyMode), id: \.self) {
                            Text($0.title).tag($0)
                        }
                    }
                }
            } footer: {
                if let note = viewModel.oracleSSLModeNote ?? viewModel.mssqlSSLModeNote {
                    Text(note)
                }
            }
        }
        if viewModel.usesCertificateSection {
            ConnectionSSLSection(
                viewModel: viewModel,
                onChooseFile: { present(.certificate($0)) },
                onChoosePKCS12: { present(.pkcs12) },
                onPaste: { pasteTarget = $0 }
            )
        }
    }

    // MARK: - Connection Section

    @ViewBuilder
    private func connectionSection(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        Section {
            LabeledFormField("Name", text: $viewModel.name, prompt: Text("Optional"), input: .name)
                .id(FormAnchor.connection)

            // A new connection chose its engine on the step before; Back returns there.
            if viewModel.isEditing, DatabaseType.mobileSupportedTypes.contains(viewModel.type) {
                Picker("Database Type", selection: $viewModel.type) {
                    ForEach(DatabaseType.mobileSupportedTypes, id: \.rawValue) { dbType in
                        Label {
                            Text(dbType.mobileDisplayName)
                        } icon: {
                            Image(dbType.iconName)
                                .renderingMode(.template)
                                .resizable()
                                .scaledToFit()
                                .frame(width: 20, height: 20)
                        }
                        .tag(dbType)
                    }
                }
            } else if viewModel.isEditing {
                LabeledContent("Database Type", value: viewModel.type.mobileDisplayName)
            }
        } header: {
            Text("Connection")
        } footer: {
            // Secrets sit on several pages, and every type of connection has this section.
            FormSectionFooter(failure: viewModel.credentialError)
        }
    }

    @ViewBuilder
    private func organizationSection(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        let graph = LibraryGroupGraph(groups: appState.groupChoices(including: viewModel.groupId))
        Section("Organization") {
            SymbolPickerRow(selection: $viewModel.iconName, subject: .connection(viewModel.type))

            Picker("Group", selection: $viewModel.groupId) {
                Text("None").tag(UUID?.none)
                ForEach(graph.flattened(), id: \.id) { entry in
                    Text(verbatim: graph.pathNames(to: entry.id).joined(separator: " / "))
                        .tag(Optional(entry.id))
                }
            }
            .pickerStyle(.menu)

            ConnectionTagsRow(tags: appState.tags, selection: $viewModel.tagIds)

            Picker("Environment", selection: $viewModel.environment) {
                ForEach(ConnectionEnvironment.allCases) { environment in
                    Text(environment.displayName).tag(environment)
                }
            }
            .pickerStyle(.menu)
        }
    }

    // MARK: - SQLite Section

    @ViewBuilder
    private func sqliteSection(viewModel: ConnectionFormViewModel) -> some View {
        Section {
            if let url = viewModel.selectedFileURL {
                selectedFileRow(url, viewModel: viewModel)
            }

            Button {
                pendingFilePicker = .sqliteDatabase
                activeFilePicker = .sqliteDatabase
            } label: {
                Label("Open Database File…", systemImage: "folder")
            }

            Button {
                showNewDatabaseAlert = true
            } label: {
                Label("Create New Database…", systemImage: "plus.circle")
            }
            .id(FormAnchor.databaseFile)
        } header: {
            Text("Database File")
        } footer: {
            FormSectionFooter(failure: viewModel.fileError)
        }
        Section {
            // The key is the connection's password, so the Keychain and iCloud keep it under the Mac's item.
            LabeledFormField("Encryption Key", text: $viewModel.password, prompt: Text("Optional"), input: .secret)
        } footer: {
            Text("Only for a file encrypted with SQLCipher. A new database is encrypted with the key you enter.")
        }
    }

    // MARK: - DuckDB Section

    @ViewBuilder
    private func duckDBSection(viewModel: ConnectionFormViewModel) -> some View {
        if let refusal = viewModel.duckDBConnectionTypeRefusal {
            Section {
                Label(MacOnlyConnection.status, systemImage: "laptopcomputer")
            } footer: {
                Text(verbatim: refusal.localizedDescription)
            }
        } else {
            duckDBFileSections(viewModel: viewModel)
        }
    }

    @ViewBuilder
    private func duckDBFileSections(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        Section("Mode") {
            Toggle("In-Memory Database", isOn: $viewModel.duckDBInMemory)
        }

        if !viewModel.duckDBInMemory {
            Section {
                if let url = viewModel.selectedFileURL {
                    selectedFileRow(url, viewModel: viewModel)
                }

                Button {
                    pendingFilePicker = .duckdbDatabase
                    activeFilePicker = .duckdbDatabase
                } label: {
                    Label("Open Database File…", systemImage: "folder")
                }

                Button {
                    showNewDatabaseAlert = true
                } label: {
                    Label("Create New Database…", systemImage: "plus.circle")
                }
                .id(FormAnchor.databaseFile)
            } header: {
                Text("Database File")
            } footer: {
                FormSectionFooter(failure: viewModel.fileError)
            }

            Section {
                Toggle("Allow File Access", isOn: $viewModel.duckDBAllowsFileAccess)
                    .disabled(!viewModel.canAllowDuckDBFileAccess)
            } footer: {
                Text("Let SQL read and write files outside this database. Turn it on only for a file you trust.")
            }
        }
    }

    @ViewBuilder
    private func selectedFileRow(_ url: URL, viewModel: ConnectionFormViewModel) -> some View {
        HStack {
            Image(systemName: "doc.fill")
                .foregroundStyle(.blue)
            VStack(alignment: .leading) {
                Text(url.lastPathComponent)
                    .font(.body)
                Text(url.deletingLastPathComponent().lastPathComponent)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Button {
                viewModel.clearSelectedFile()
            } label: {
                Image(systemName: "xmark.circle.fill")
                    .foregroundStyle(Color.secondary)
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.borderless)
            .accessibilityLabel(Text("Remove File"))
        }
    }

    // MARK: - Server Section

    private static let hostPrompt = Text(verbatim: "db.example.com")

    @ViewBuilder
    private func oracleSection(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        Section("Oracle") {
            Picker(String(localized: "Connect Using"), selection: $viewModel.oracleConnectionType) {
                Text(String(localized: "Service Name")).tag(OracleConnectionOptions.IdentifierMode.service)
                Text("SID").tag(OracleConnectionOptions.IdentifierMode.sid)
            }
            .pickerStyle(.segmented)

            if viewModel.oracleConnectionType == .service {
                LabeledFormField(
                    "Service Name",
                    text: $viewModel.oracleServiceName,
                    prompt: Text(verbatim: "ORCL"),
                    input: .identifier(.asciiCapable)
                )
            } else {
                LabeledFormField(
                    "SID",
                    text: $viewModel.oracleSID,
                    prompt: Text(verbatim: "XE"),
                    input: .identifier(.asciiCapable)
                )
            }

            Picker(String(localized: "Role"), selection: $viewModel.oracleRole) {
                Text(String(localized: "Normal")).tag(OracleConnectionOptions.Role.normal)
                Text(verbatim: "SYSDBA").tag(OracleConnectionOptions.Role.sysdba)
                Text(verbatim: "SYSOPER").tag(OracleConnectionOptions.Role.sysoper)
            }

            Picker(
                String(localized: "Network Encryption"),
                selection: $viewModel.oracleNetworkEncryption
            ) {
                Text(String(localized: "Accepted")).tag(OracleConnectionOptions.NetworkEncryption.accepted)
                Text(String(localized: "Rejected")).tag(OracleConnectionOptions.NetworkEncryption.rejected)
                Text(String(localized: "Requested")).tag(OracleConnectionOptions.NetworkEncryption.requested)
                Text(SSLModeChoice.require.title).tag(OracleConnectionOptions.NetworkEncryption.required)
            }
        }
    }

    private func mongoSection(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        return Section("MongoDB") {
            LabeledFormField(
                "Auth Database",
                text: $viewModel.mongoAuthSource,
                prompt: Text(verbatim: "admin"),
                input: .identifier(.asciiCapable)
            )
            Picker("Auth Mechanism", selection: $viewModel.mongoAuthMechanism) {
                Text("Default").tag("")
                Text(verbatim: "SCRAM-SHA-1").tag("SCRAM-SHA-1")
                Text(verbatim: "SCRAM-SHA-256").tag("SCRAM-SHA-256")
                Text(verbatim: "X.509").tag("MONGODB-X509")
                Text("AWS IAM").tag("MONGODB-AWS")
            }
            LabeledFormField(
                "Replica Set",
                text: $viewModel.mongoReplicaSet,
                prompt: Text("Optional"),
                input: .identifier(.asciiCapable)
            )
            Toggle("Use SRV Record", isOn: $viewModel.mongoUsesSRV)
        }
    }

    @ViewBuilder
    private func serverSection(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        Section {
            if viewModel.type == .mongodb {
                LabeledFormField(
                    "Hosts",
                    text: $viewModel.mongoHosts,
                    prompt: Self.hostPrompt,
                    input: .identifier(.URL)
                )
            } else {
                LabeledFormField("Host", text: $viewModel.host, prompt: Self.hostPrompt, input: .identifier(.URL))
                LabeledFormField(
                    "Port",
                    text: $viewModel.port,
                    prompt: Text(verbatim: viewModel.type.defaultPort),
                    input: .number
                )
            }
            if let entraSignIn = viewModel.entraSignIn {
                if entraSignIn == .token {
                    LabeledFormField("Access Token", text: $viewModel.password, prompt: Text("Required"), input: .secret)
                }
            } else {
                LabeledFormField(
                    "Username",
                    text: $viewModel.username,
                    prompt: Text("Optional"),
                    input: .identifier(.asciiCapable)
                )
                if !viewModel.signsInWithIAM {
                    LabeledFormField("Password", text: $viewModel.password, prompt: Text("Optional"), input: .secret)
                }
            }
        } header: {
            Text("Server")
        } footer: {
            if viewModel.entraSignIn == .token {
                Text("Access tokens expire. Paste a new one when the server refuses it.")
            } else if viewModel.type == .redis {
                Text("Username is for Redis 6 and later ACL users. Leave it empty for password-only servers.")
            } else if viewModel.type == .mongodb {
                if let issue = viewModel.mongoHostsIssue {
                    Text(issue)
                } else {
                    Text("Separate the servers of a replica set with commas.")
                }
            }
        }
        if viewModel.offersIAM {
            ConnectionAuthenticationSection(
                viewModel: viewModel,
                onChooseKeyFile: { present(.serviceAccountKey) },
                onPasteKey: { pastingServiceAccountKey = true }
            )
        }
        Section("Database") {
            LabeledFormField("Database Name", text: $viewModel.database, prompt: Text("Optional"))
        }
    }

    // MARK: - Cloudflare D1 Sections

    @ViewBuilder
    private func cloudflareD1Sections(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        Section {
            LabeledFormField(
                verbatim: ConnectionFormViewModel.cloudflareAccountIdLabel,
                text: $viewModel.cloudflareAccountId,
                prompt: Text("Required"),
                input: .identifier(.asciiCapable)
            )
            // The token is the connection's password, so the Keychain and iCloud keep it under the Mac's item.
            LabeledFormField("API Token", text: $viewModel.password, prompt: Text("Required"), input: .secret)
        } header: {
            Text("Authentication")
        } footer: {
            Text("Copy the Account ID from the Cloudflare dashboard. The API token needs the D1 Edit permission.")
        }
        Section {
            NavigationLink {
                CloudflareD1DatabasePicker(
                    selection: $viewModel.database,
                    credentials: viewModel.cloudflareD1Credentials,
                    list: cloudflareD1Databases
                )
            } label: {
                LabeledContent {
                    if viewModel.database.isEmpty {
                        Text("Required")
                    } else {
                        Text(verbatim: viewModel.database)
                    }
                } label: {
                    Text("Database")
                }
            }
        } header: {
            Text("Database")
        } footer: {
            if !viewModel.cloudflareD1Credentials.isComplete {
                Text("Enter the Account ID and API Token to choose a database.")
            }
        }
    }

    // MARK: - SSH Section

    @ViewBuilder
    private func sshSection(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        Section {
            Toggle("SSH Tunnel", isOn: $viewModel.sshEnabled)
        }

        if viewModel.sshEnabled {
            Section {
                Group {
                    LabeledFormField(
                        "SSH Host",
                        text: $viewModel.sshHost,
                        prompt: Text(verbatim: "bastion.example.com"),
                        input: .identifier(.URL)
                    )
                    LabeledFormField("SSH Port", text: $viewModel.sshPort, prompt: Text(verbatim: "22"), input: .number)
                    LabeledFormField("SSH Username", text: $viewModel.sshUsername, prompt: Text("Required"))

                    Picker("Auth Method", selection: $viewModel.sshAuthMethod) {
                        Text("Password").tag(SSHConfiguration.SSHAuthMethod.password)
                        Text("Private Key").tag(SSHConfiguration.SSHAuthMethod.privateKey)
                        Text("Keyboard Interactive").tag(SSHConfiguration.SSHAuthMethod.keyboardInteractive)
                    }
                }
                .disabled(viewModel.sshFollowsMacProfile)
            } header: {
                Text("SSH Server")
            } footer: {
                if viewModel.sshFollowsMacProfile {
                    Text("This tunnel follows an SSH profile on your Mac. Change the server there.")
                } else if let note = viewModel.sshAuthMethodNote {
                    Text(note)
                }
            }

            if viewModel.sshAuthMethod == .password {
                Section("SSH Password") {
                    if viewModel.sshFollowsMacProfile, viewModel.hasSSHProfilePassword {
                        Text("Signs in with the SSH profile's password from iCloud Keychain.")
                            .foregroundStyle(.secondary)
                    } else {
                        LabeledFormField("Password", text: $viewModel.sshPassword, prompt: Text("Required"), input: .secret)
                    }
                }
            } else if viewModel.sshAuthMethod == .privateKey {
                privateKeySection(viewModel: viewModel)
            } else if viewModel.sshAuthMethod == .keyboardInteractive {
                Section {
                    LabeledFormField("Password", text: $viewModel.sshPassword, prompt: Text("Optional"), input: .secret)
                } header: {
                    Text("SSH Password")
                } footer: {
                    Text("Answers the server's password prompt. TablePro asks you for anything else when you connect.")
                }
            }

            if viewModel.offersTwoFactor {
                twoFactorSection(viewModel: viewModel)
            }

            JumpHostsSection(viewModel: viewModel, isEditable: !viewModel.sshFollowsMacProfile) { pushedJumpHostId = $0 }

            if let route = viewModel.macRoute {
                MacRouteSection(viewModel: viewModel, route: route)
            }
        }
    }

    @ViewBuilder
    private func twoFactorSection(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        Section {
            Picker("TOTP", selection: $viewModel.totpMode) {
                ForEach(TOTPMode.allCases) { mode in
                    Text(mode.displayName).tag(mode)
                }
            }
            if viewModel.totpMode == .autoGenerate {
                LabeledFormField("TOTP Secret", text: $viewModel.totpSecret, prompt: Text("Required"), input: .secret)
                    .textInputAutocapitalization(.characters)
                    .autocorrectionDisabled()
                Picker("Algorithm", selection: $viewModel.totpAlgorithm) {
                    ForEach(TOTPAlgorithm.allCases) { algorithm in
                        Text(verbatim: algorithm.rawValue).tag(algorithm)
                    }
                }
                Picker("Digits", selection: $viewModel.totpDigits) {
                    Text(verbatim: "6").tag(6)
                    Text(verbatim: "8").tag(8)
                }
                Picker("Period", selection: $viewModel.totpPeriod) {
                    Text("30 seconds").tag(30)
                    Text("60 seconds").tag(60)
                }
            }
        } header: {
            Text("Two-Factor Authentication")
        } footer: {
            if viewModel.totpMode == .autoGenerate {
                Text("The Base32 secret from your authenticator setup. TablePro enters the code when the server asks.")
            } else {
                Text("If the SSH server asks for a verification code, TablePro asks you for it when you connect.")
            }
        }
    }

    @ViewBuilder
    private func privateKeySection(viewModel: ConnectionFormViewModel) -> some View {
        @Bindable var viewModel = viewModel
        Section {
            Picker("Input Method", selection: $viewModel.sshKeyInputMode) {
                ForEach(ConnectionFormViewModel.KeyInputMode.allCases, id: \.self) { mode in
                    Text(mode.displayName).tag(mode)
                }
            }
            .pickerStyle(.segmented)

            if viewModel.sshKeyInputMode == .file {
                Button {
                    pendingFilePicker = .sshKey
                    activeFilePicker = .sshKey
                } label: {
                    HStack {
                        if viewModel.sshKeyPath.isEmpty {
                            Text("Select Private Key…")
                        } else {
                            Text(verbatim: URL(fileURLWithPath: viewModel.sshKeyPath).lastPathComponent)
                        }
                        Spacer()
                        Image(systemName: "folder")
                    }
                }
            } else {
                TextEditor(text: $viewModel.sshKeyContent)
                    .font(.system(.caption, design: .monospaced))
                    .frame(minHeight: 120)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .overlay(alignment: .topLeading) {
                        if viewModel.sshKeyContent.isEmpty {
                            Text("Paste private key (PEM format)")
                                .font(.system(.caption, design: .monospaced))
                                .foregroundStyle(.tertiary)
                                .padding(.top, 8)
                                .padding(.leading, 4)
                                .allowsHitTesting(false)
                        }
                    }
            }

            LabeledFormField("Passphrase", text: $viewModel.sshKeyPassphrase, prompt: Text("Optional"), input: .secret)
        } header: {
            Text("Private Key")
        } footer: {
            // A failed file pick says nothing about a key pasted after it.
            if viewModel.sshKeyInputMode == .file {
                FormSectionFooter(failure: viewModel.sshKeyFileError)
            }
        }
    }

    // MARK: - Actions

    private func handleTest() async {
        await viewModel.testConnection(appState: appState)
        if let result = viewModel.testResult {
            if result.success { hapticSuccess.toggle() } else { hapticError.toggle() }
        }
    }

    private var confirmingReconnect: Binding<Bool> {
        Binding(
            get: { reconnectingConnectionName != nil },
            set: { if !$0 { reconnectingConnectionName = nil } }
        )
    }

    // A save that redials drops the session, and the server rolls back the transaction it held.
    private func handleSave() {
        let current = appState.connections.first { $0.id == viewModel.connectionId }
        if let current, viewModel.redialsAfterSave(over: current),
           appState.sessionTransactions.hold(for: current.id) != nil {
            reconnectingConnectionName = current.name.isEmpty ? current.host : current.name
            return
        }
        save()
    }

    private func save() {
        Task {
            guard let savedId = await viewModel.save(appState: appState, secureStore: appState.secureStore) else {
                failedSaves += 1
                return
            }
            onSaved(savedId)
        }
    }

    // MARK: - Helpers

    private func contentTypes(for picker: ActiveFilePicker?) -> [UTType] {
        switch picker {
        case .sqliteDatabase: return sqliteContentTypes
        case .duckdbDatabase: return duckDBContentTypes
        case .certificate: return certificateContentTypes
        case .pkcs12: return pkcs12ContentTypes
        case .serviceAccountKey: return [.json]
        default: return [.data]
        }
    }

    private var certificateContentTypes: [UTType] {
        [UTType.x509Certificate, .text, .data]
    }

    private var pkcs12ContentTypes: [UTType] {
        let extensions = ["p12", "pfx"]
        return [UTType.pkcs12] + extensions.compactMap { UTType(filenameExtension: $0) } + [.data]
    }

    private var sqliteContentTypes: [UTType] {
        let extensions = ["db", "db3", "s3db", "sl3", "sqlite", "sqlite3", "sqlitedb"]
        return [UTType.database] + extensions.compactMap { UTType(filenameExtension: $0) } + [.data]
    }

    private var duckDBContentTypes: [UTType] {
        let extensions = ["duckdb", "ddb"]
        return extensions.compactMap { UTType(filenameExtension: $0) } + [.data]
    }
}
