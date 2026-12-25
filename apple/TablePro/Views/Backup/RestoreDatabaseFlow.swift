//
//  RestoreDatabaseFlow.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProSQLGrammar

// The source file can change by Change File or a drop, so the form always shows before a restore runs.
struct RestoreDatabaseFlow: View {
    @Binding var isPresented: Bool
    let connection: DatabaseConnection
    let initialDatabase: String

    @StateObject private var service = NativeDumpService(kind: .restore)
    @State private var sourceURL: URL
    @State private var fileChoice = 0
    @State private var databases: [BackupScopeLoader.Container] = []
    @State private var database: String
    @State private var isLoadingDatabases = true
    @State private var loadFailure: String?
    @State private var phase: Phase = .form
    @State private var hostWindow: NSWindow?
    @State private var progress: TransferProgress?

    private enum Phase: Equatable {
        case form
        case running(database: String)
        case finished(database: String, skippedSettings: [String])
        case failed(message: String, targetMayBeModified: Bool)
        case cancelled
    }

    init(isPresented: Binding<Bool>, connection: DatabaseConnection, initialDatabase: String, sourceURL: URL) {
        _isPresented = isPresented
        self.connection = connection
        self.initialDatabase = initialDatabase
        _sourceURL = State(initialValue: sourceURL)
        _database = State(initialValue: initialDatabase)
    }

    var body: some View {
        TransferScaffold(
            String(localized: "Restore Database"),
            lead: String(localized: "The engine's own tool writes the backup into the database you choose."),
            stage: stage
        ) {
            form
        } actions: {
            Button(String(localized: "Cancel")) { isPresented = false }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Restore")) { Task { await startRestore(database: database) } }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .disabled(isLoadingDatabases || database.isEmpty)
        } running: {
            if case .running(let database) = phase {
                TransferProgressSheet(
                    progress: service.state.restoreProgress(database: database, last: progress)
                ) {
                    service.cancel()
                }
            }
        } finished: {
            if let outcome = resultOutcome {
                BackupTransferResultView(
                    kind: .restore,
                    outcome: outcome,
                    onClose: { isPresented = false },
                    onShowInFinder: nil
                )
            }
        }
        .background {
            WindowAccessor { window in hostWindow = window }
        }
        .onChange(of: serviceState) { newState in
            handleServiceStateChange(newState)
        }
        .onExitCommand {
            if case .running = phase { return }
            isPresented = false
        }
        .task { await loadDatabases() }
    }

    private var stage: TransferStage {
        switch phase {
        case .form: return .form
        case .running: return .running
        case .finished, .failed, .cancelled: return .finished
        }
    }

    private var resultOutcome: BackupJobOutcome? {
        switch phase {
        case .form, .running:
            return nil
        case .finished(let database, let skippedSettings):
            return .restoreSuccess(database: database, source: sourceURL, skippedSettings: skippedSettings)
        case .failed(let message, let targetMayBeModified):
            return .failure(message: message, targetMayBeModified: targetMayBeModified)
        case .cancelled:
            return .cancelled
        }
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let loadFailure {
                NoticeBar(
                    severity: .warning,
                    message: String(localized: "Couldn't Load the Databases"),
                    detail: loadFailure,
                    actions: [PaneAction(String(localized: "Try Again"), identifier: "restore-databases-retry") {
                        isLoadingDatabases = true
                        Task { await loadDatabases() }
                    }],
                    detailIdentifier: "restore-databases-error"
                )
            }
            fields
        }
        .frame(minWidth: 440, idealWidth: 480)
        .fixedSize(horizontal: false, vertical: true)
        .transferFileDrop(isEnabled: phase == .form, choice: $fileChoice) { urls in
            adopt(urls)
        }
    }

    private var fields: some View {
        Form {
            LabeledContent(String(localized: "Backup File")) {
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        PathControl(
                            path: sourceURL.path(percentEncoded: false),
                            accessibilityLabel: String(localized: "Backup File"),
                            accepts: RestoreSourcePanel.acceptsFolder(for: connection.type) ? .filesAndFolders : .files
                        ) { path in
                            adopt([URL(fileURLWithPath: path)])
                        }
                        .help(sourceURL.path(percentEncoded: false))
                        .accessibilityIdentifier("restore-source")
                        if let size = sourceSize {
                            Text(size)
                                .font(.callout)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                    Button(String(localized: "Change File…")) {
                        Task { await chooseFile() }
                    }
                }
            }
            if databases.count > 1 {
                Picker(String(localized: "Restore Into"), selection: $database) {
                    ForEach(databases, id: \.name) { container in
                        Text(container.displayName).tag(container.name)
                    }
                }
                .pickerStyle(.menu)
            } else {
                LabeledContent(String(localized: "Restore Into")) {
                    if isLoadingDatabases {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.small)
                                .accessibilityHidden(true)
                            Text("Loading databases…")
                                .foregroundStyle(.secondary)
                        }
                    } else {
                        Text(databases.first?.displayName ?? database)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollDisabled(true)
    }

    private var sourceSize: String? {
        guard let values = try? sourceURL.resourceValues(forKeys: [.fileSizeKey, .isDirectoryKey]),
              values.isDirectory != true, let bytes = values.fileSize else { return nil }
        return ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
    }

    private func adopt(_ urls: [URL]) {
        let resolution = TransferFileDrop.resolve(
            urls,
            rule: .dump(acceptsFolder: RestoreSourcePanel.acceptsFolder(for: connection.type)),
            formats: [],
            readsRows: { _ in nil }
        )
        guard let file = resolution.files.first, phase == .form else { return }
        sourceURL = file.url
    }

    @MainActor
    private func chooseFile() async {
        fileChoice += 1
        let choice = fileChoice
        guard let url = await RestoreSourcePanel.choose(for: connection.type, window: hostWindow),
              choice == fileChoice, phase == .form else { return }
        sourceURL = url
    }

    // SQLite and DuckDB report no database list, so the one they name is the target.
    @MainActor
    private func loadDatabases() async {
        guard isLoadingDatabases else { return }
        defer { isLoadingDatabases = false }
        do {
            let loaded = try await BackupScopeLoader.databases(for: connection)
            loadFailure = nil
            databases = loaded
            if !loaded.contains(where: { $0.name == database }) {
                database = loaded.first?.name ?? initialDatabase
            }
        } catch {
            // The database the window is on stays the target, and the notice says the rest are missing.
            loadFailure = error.localizedDescription
            if database.isEmpty { database = connection.database }
        }
    }

    private var serviceState: NativeDumpState { service.state }

    // DuckDB writes either one `.duckdb` file or a folder of Parquet; only the file system says which.
    private var formatId: String? {
        let formats = NativeDumpRegistry.formats(for: connection.type)
        guard formats.count > 1 else { return formats.first?.id }
        var isDirectory: ObjCBool = false
        FileManager.default.fileExists(atPath: sourceURL.path, isDirectory: &isDirectory)
        return formats.first { $0.producesDirectory == isDirectory.boolValue }?.id ?? formats[0].id
    }

    private func handleServiceStateChange(_ state: NativeDumpState) {
        switch state {
        case .running(let database, _, _, _):
            phase = .running(database: database)
            progress = state.restoreProgress(database: database, last: progress)
        case .finished(let database, _, _, let skippedSettings):
            phase = .finished(database: database, skippedSettings: skippedSettings)
            CatalogChangeService.post(
                .changed(CatalogChange(connectionId: connection.id, database: database, kinds: .everything))
            )
        case .failed(let message, let targetMayBeModified):
            phase = .failed(message: message, targetMayBeModified: targetMayBeModified)
            if targetMayBeModified {
                CatalogChangeService.post(.changed(CatalogChange(connectionId: connection.id, kinds: .everything)))
            }
        case .cancelled:
            phase = .cancelled
            CatalogChangeService.post(.changed(CatalogChange(connectionId: connection.id, kinds: .everything)))
        case .idle, .cancelling:
            break
        }
    }

    // The dump tools overwrite without asking, so the confirmation is the last step before a write.
    private func startRestore(database: String) async {
        guard let message = RestoreConfirmationText.message(for: connection.type, formatId: formatId) else {
            phase = .failed(
                message: NativeDumpError.unsupportedDatabase.localizedDescription, targetMayBeModified: false)
            return
        }
        guard await AlertHelper.confirm(
            title: String(
                format: String(localized: "Restore into \u{201C}%@\u{201D}?"), database),
            message: message,
            confirmButton: String(localized: "Restore"),
            window: hostWindow
        ) else { return }
        guard await NativeDumpPasswordExposure.confirm(
            connection: connection,
            formatId: formatId,
            window: hostWindow
        ) else { return }
        phase = .running(database: database)
        do {
            try await service.start(
                connection: connection,
                database: database,
                fileURL: sourceURL,
                formatId: formatId
            )
        } catch {
            phase = .failed(message: error.localizedDescription, targetMayBeModified: false)
        }
    }
}
