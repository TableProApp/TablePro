//
//  BackupDatabaseFlow.swift
//  TablePro
//
//  Back Up Database: one form that picks databases, objects, format and folder, then a
//  batch that writes one file per database through `NativeDumpService`.
//

import AppKit
import SwiftUI
import TableProPluginKit

struct BackupDatabaseFlow: View {
    @Binding var isPresented: Bool
    let connection: DatabaseConnection
    let initialDatabase: String
    // Databases the sidebar had selected when Back Up was chosen. Empty means the sheet falls back
    // to the database the window is browsing.
    var preselectedDatabases: Set<String> = []

    @StateObject private var model: BackupScopeModel
    @StateObject private var batch = NativeDumpBatch()
    @State private var phase: Phase = .plan
    @State private var formatId: String
    @State private var directory: URL
    @State private var startedAt: ContinuousClock.Instant?

    // The window this flow is hosted in. `NSApp.keyWindow` at the moment a panel is presented is
    // whatever is frontmost, which during a sheet transition is not this flow's own window.
    @State private var hostWindow: NSWindow?

    @AppStorage(PreferenceKeys.lastBackupDirectory.name, store: AppStorageEnvironment.shared.defaults)
    private var lastBackupDirectory = ""

    private enum Phase: Equatable {
        case plan
        case running
        case finished(outcomes: [NativeDumpBatchOutcome], directory: URL)
    }

    init(
        isPresented: Binding<Bool>,
        connection: DatabaseConnection,
        initialDatabase: String,
        preselectedDatabases: Set<String> = []
    ) {
        self._isPresented = isPresented
        self.connection = connection
        self.initialDatabase = initialDatabase
        self.preselectedDatabases = preselectedDatabases
        let formats = NativeDumpRegistry.formats(for: connection.type)
        self._formatId = State(initialValue: formats.first?.id ?? "default")
        self._model = StateObject(
            wrappedValue: BackupScopeModel(
                connection: connection,
                objectScope: NativeDumpRegistry.descriptor(for: connection.type)?.objectScope
                    ?? .unsupported(reason: "")
            )
        )
        let stored = AppStorageEnvironment.shared.defaults
            .string(forKey: PreferenceKeys.lastBackupDirectory.name) ?? ""
        self._directory = State(initialValue: Self.resolveDirectory(stored))
    }

    private var stage: TransferStage {
        switch phase {
        case .plan: return .form
        case .running: return .running
        case .finished: return .finished
        }
    }

    private var formats: [NativeDumpDescriptor.ArchiveFormat] {
        NativeDumpRegistry.formats(for: connection.type)
    }

    private var format: NativeDumpDescriptor.ArchiveFormat {
        formats.first { $0.id == formatId } ?? formats.first
            ?? NativeDumpDescriptor.ArchiveFormat(fileExtension: "dump", contentDescription: "")
    }

    var body: some View {
        TransferScaffold(
            String(localized: "Back Up Database"),
            lead: String(localized: "Each database is written to its own file."),
            stage: stage
        ) {
            BackupPlanForm(
                model: model,
                formats: formats,
                formatId: $formatId,
                directory: $directory,
                currentDatabase: currentDatabase
            ) {
                Task { await loadDatabases() }
            }
        } status: {
            if !model.rows.isEmpty {
                TransferStatusText(model.summary())
            }
        } actions: {
            Button(String(localized: "Cancel")) { isPresented = false }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Back Up")) { Task { await start() } }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .disabled(!model.canRun)
        } running: {
            TransferProgressSheet(progress: batch.state.transferProgress) { batch.cancel() }
        } finished: {
            if case .finished(let outcomes, let directory) = phase {
                BackupTransferResultView(
                    kind: .backup,
                    outcome: .batch(outcomes: outcomes, directory: directory),
                    onClose: { isPresented = false },
                    onShowInFinder: {
                        NSWorkspace.shared.activateFileViewerSelecting(
                            outcomes.filter(\.succeeded).map(\.destination)
                        )
                    }
                )
            }
        }
        .onExitCommand {
            guard phase != .running else { return }
            isPresented = false
        }
        .background { WindowAccessor { window in hostWindow = window } }
        .task { await loadDatabases() }
    }

    private var currentDatabase: String? {
        if preselectedDatabases.count == 1 { return preselectedDatabases.first }
        return initialDatabase.nilIfEmpty ?? connection.database.nilIfEmpty
    }

    private func loadDatabases() async {
        await model.loadDatabases(
            preselecting: preselectedDatabases,
            activeDatabase: initialDatabase.nilIfEmpty
        )
    }

    // MARK: - Run

    @MainActor
    private func start() async {
        guard model.canRun else { return }
        guard await confirmPasswordExposureIfNeeded() else { return }

        let timestamp = NativeDumpDestination.timestamp(Date())
        let scopes = model.scopes()
        // Named after what the tree showed, not after the engine's identity for it: a SQLite
        // connection identifies its database by the file's whole path, and a dump called
        // `_Users_me_Library_..._Chinook.sqlite-2026-09-06.sql` helps nobody.
        let plan = NativeDumpDestination.plan(
            databases: scopes.map(\.label),
            in: directory,
            timestamp: timestamp,
            fileExtension: format.fileExtension
        )

        var items: [NativeDumpBatchItem] = []
        for (index, entry) in scopes.enumerated() {
            let expanded = await BackupScopeLoader.expandDependents(
                entry.scope, connection: connection, database: entry.database
            )
            items.append(
                NativeDumpBatchItem(
                    database: entry.database,
                    scope: expanded.scope,
                    destination: plan[index].url,
                    blockedReason: expanded.blockedReason,
                    label: entry.label
                )
            )
        }

        startedAt = .now
        phase = .running
        await batch.run(connection: connection, items: items, formatId: formatId)
        lastBackupDirectory = directory.path(percentEncoded: false)
        phase = .finished(outcomes: batch.state.outcomes, directory: directory)
        report(batch.state.outcomes)
    }

    private func report(_ outcomes: [NativeDumpBatchOutcome]) {
        guard let startedAt else { return }
        self.startedAt = nil
        let failures = outcomes.filter { !$0.succeeded }
        let outcome: OperationOutcome
        if failures.isEmpty, let first = outcomes.first {
            outcome = .succeeded(
                OperationSummary(fileURL: outcomes.count == 1 ? first.destination : directory)
            )
        } else {
            outcome = .failed(
                reason: String.localizedStringWithFormat(
                    String(localized: "%1$lld of %2$lld databases were not backed up."),
                    Int64(failures.count),
                    Int64(outcomes.count)
                )
            )
        }
        OperationCompletionReporter.shared.report(
            OperationCompletion(
                kind: .backup,
                owner: .connection(connection.id),
                connectionId: connection.id,
                connectionName: connection.name,
                databaseName: outcomes.count == 1 ? outcomes.first?.database : nil,
                elapsed: startedAt.duration(to: .now),
                outcome: outcome
            )
        )
    }

    @MainActor
    private func confirmPasswordExposureIfNeeded() async -> Bool {
        await NativeDumpPasswordExposure.confirm(
            connection: connection,
            formatId: formatId,
            window: hostWindow
        )
    }

    // A folder the user can actually write to. A remembered path can be on a volume that is no
    // longer mounted, and an open panel that starts nowhere opens at the last place the app used
    // rather than at anything to do with backups.
    private static func resolveDirectory(_ stored: String) -> URL {
        if !stored.isEmpty {
            let url = URL(fileURLWithPath: stored)
            var isDirectory: ObjCBool = false
            if FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory),
               isDirectory.boolValue {
                return url
            }
        }
        return FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser
    }
}
