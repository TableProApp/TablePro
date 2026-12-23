//
//  StoragePartsView.swift
//  TablePro
//

import os
import SwiftUI
import TableProPluginKit
import TableProSQLGrammar
import TableProUIModels

// A failed or refused action never replaces the list it acted on, and neither does a failed reload.
// The session holds it, so a command still running shows its progress when the pane comes back.
internal struct StoragePartsPaneState {
    internal enum Display: Equatable {
        case loading
        case loadFailed(String)
        case empty
        case parts
    }

    internal struct Job: Equatable {
        let title: String
        let since: ContinuousClock.Instant
    }

    private(set) var parts: [PluginStoragePart] = []
    private(set) var isLoading = true
    // Takes the pane's place while no list is shown, and sits over the list otherwise.
    private(set) var loadError: String?
    // From the click until the list is read again, with the questions it asks in between.
    private(set) var isCommandInFlight = false
    // Only while the statement is on its way: nothing runs before it is confirmed and authorized.
    private(set) var job: Job?
    var failure: ErrorPresentation?

    var display: Display {
        guard parts.isEmpty else { return .parts }
        if let loadError { return .loadFailed(loadError) }
        return isLoading ? .loading : .empty
    }

    mutating func beginLoad() {
        isLoading = true
        loadError = nil
    }

    mutating func finishLoad(_ parts: [PluginStoragePart]) {
        self.parts = parts
        isLoading = false
    }

    mutating func failLoad(_ message: String) {
        isLoading = false
        loadError = message
    }

    // False while another command is in flight.
    mutating func beginCommand() -> Bool {
        guard !isCommandInFlight else { return false }
        isCommandInFlight = true
        return true
    }

    mutating func beginJob(_ title: String) {
        job = Job(title: title, since: .now)
    }

    mutating func endCommand() {
        job = nil
        isCommandInFlight = false
    }

    mutating func actionEnded(_ failure: GatedOperationFailure, title: String) {
        guard let message = failure.message else { return }
        self.failure = ErrorPresentation(title: title, message: message)
    }
}

// What the pane says, kept apart so the wording is testable.
internal enum StoragePartsWording {
    static var loadFailed: String { String(localized: "Couldn't Read the Parts") }

    static func dropQuestion(_ partition: String) -> String {
        String(format: String(localized: "Drop Partition “%@”?"), partition)
    }

    static func detachQuestion(_ partition: String) -> String {
        String(format: String(localized: "Detach Partition “%@”?"), partition)
    }

    static func optimizeFailed(_ table: String) -> String {
        String(format: String(localized: "Couldn't Optimize “%@”"), table)
    }

    static func dropFailed(_ partition: String) -> String {
        String(format: String(localized: "Couldn't Drop Partition “%@”"), partition)
    }

    static func detachFailed(_ partition: String) -> String {
        String(format: String(localized: "Couldn't Detach Partition “%@”"), partition)
    }

    static func optimizing(_ table: String) -> String {
        String(format: String(localized: "Optimizing “%@”"), table)
    }

    static func dropping(_ partition: String) -> String {
        String(format: String(localized: "Dropping partition “%@”"), partition)
    }

    static func detaching(_ partition: String) -> String {
        String(format: String(localized: "Detaching partition “%@”"), partition)
    }
}

struct StoragePartsView: View {
    private static let logger = Logger(subsystem: "com.TablePro", category: "StoragePartsView")

    let tableName: String

    let scope: DatabaseScope
    let connection: DatabaseConnection
    let reloadToken: Int
    @Binding var pane: StoragePartsPaneState

    @State private var loadedToken: Int?
    @StateObject private var grid = StructureListGridModel<String>(accessibilityLabel: StructurePane.parts.displayName)
    @StateObject private var selection = StructureListSelection<String>()

    var body: some View {
        VStack(spacing: 0) {
            switch pane.display {
            case .loading:
                StatePane(.loading(PaneState.Loading(title: String(localized: "Loading parts"))))
                    .gridStandInBackground()
            case .loadFailed(let message):
                StatePane(.failed(PaneState.Failure(
                    title: StoragePartsWording.loadFailed,
                    message: RevealedText(message).plainText,
                    primary: retryLoad
                )))
                .gridStandInBackground()
            case .empty:
                StatePane(.empty(PaneState.Empty(title: String(localized: "No Parts"), systemImage: "square.stack.3d.up")))
                    .gridStandInBackground()
            case .parts:
                partsToolbar
                if let message = pane.loadError {
                    reloadNotice(message)
                }
                partsTable
            }
        }
        .errorAlert($pane.failure)
        .task(id: reloadToken) { await loadPartsIfNeeded() }
    }

    private var retryLoad: PaneAction {
        PaneAction(String(localized: "Try Again"), identifier: "structure-parts-retry") {
            Task { await loadParts() }
        }
    }

    // The list under it is the last one read. Coming back to the pane reads it again, so an alert here could open
    // over nothing the person did.
    private func reloadNotice(_ message: String) -> some View {
        VStack(spacing: 0) {
            NoticeBar(
                severity: .error,
                message: StoragePartsWording.loadFailed,
                detail: RevealedText(message).plainText,
                actions: [retryLoad],
                detailLineLimit: 3,
                detailIdentifier: "structure-parts-reload-error"
            )
            Divider()
        }
    }

    private var partsToolbar: some View {
        HStack(spacing: 8) {
            Group {
                Button(action: optimizeTable) {
                    Label(String(localized: "Optimize"), systemImage: "arrow.triangle.merge")
                }
                .help(String(localized: "Optimize table (merge parts)"))

                Button(action: dropSelectedPartition) {
                    Label(String(localized: "Drop Partition"), systemImage: "trash")
                }
                .disabled(selectedPart() == nil)
                .help(String(localized: "Drop selected partition"))

                Button(action: detachSelectedPartition) {
                    Label(String(localized: "Detach Partition"), systemImage: "arrow.down.doc")
                }
                .disabled(selectedPart() == nil)
                .help(String(localized: "Detach selected partition"))
            }
            .disabled(pane.isCommandInFlight)

            Spacer()

            if let job = pane.job {
                StatusLine(job.title, since: job.since, identifier: "structure-parts-progress")
            }
        }
        .padding(.horizontal)
        .padding(.vertical, 6)
    }

    private var partsTable: some View {
        let selection = selection
        return StructureListGrid(
            model: grid,
            columns: Self.columnTitles,
            defaultWidths: Self.columnWidths,
            minimumWidths: Self.columnMinimumWidths,
            rows: pane.parts.map(Self.gridRow(for:)),
            databaseType: connection.type,
            selectedIDs: selection.ids,
            select: { selection.ids = $0 },
            sortState: nil,
            checkboxColumns: [Self.activeColumn]
        )
    }

    internal static let columnWidths: [CGFloat] = [120, 200, 100, 100, 160, 60]
    internal static let columnMinimumWidths: [CGFloat] = [80, 100, 60, 60, 100, 50]
    internal static let activeColumn = 5

    static var columnTitles: [String] {
        [
            String(localized: "Partition"),
            String(localized: "Name"),
            String(localized: "Rows"),
            String(localized: "Size"),
            String(localized: "Modified"),
            String(localized: "Active"),
        ]
    }

    // A part's name is unique within its table, active or not. Active draws as the system checkbox, and the text
    // under it is what Copy takes.
    static func gridRow(for part: PluginStoragePart) -> StructureListRow<String> {
        StructureListRow(
            id: part.name,
            values: [
                part.partition,
                part.name,
                part.rows.formatted(.number.grouping(.automatic)),
                ByteSizeFormatting.string(bytes: part.bytesOnDisk),
                part.modificationTime,
                part.isActive ? "YES" : "NO",
            ],
            spokenValues: [activeColumn: part.isActive ? String(localized: "Active") : String(localized: "Inactive")],
            checks: [activeColumn: part.isActive]
        )
    }

    // MARK: - Actions

    private var storageParts: (any PluginStorageParts)? {
        DatabaseManager.shared.driver(for: scope.connectionId)?.plugin as? any PluginStorageParts
    }

    private func startCommand(_ command: @escaping @MainActor () async -> Void) {
        guard pane.beginCommand() else { return }
        Task { @MainActor in
            await command()
            pane.endCommand()
        }
    }

    private func optimizeTable() {
        startCommand {
            guard let sql = storageParts?.mergePartsStatement(table: tableName, database: scope.database) else { return }
            await run(
                sql,
                description: String(localized: "Optimize Table"),
                progress: StoragePartsWording.optimizing(tableName),
                failureTitle: StoragePartsWording.optimizeFailed(tableName),
                kind: .maintenance
            )
        }
    }

    private func dropSelectedPartition() {
        guard let part = selectedPart() else { return }
        startCommand {
            let confirmed = await AlertHelper.confirm(
                title: StoragePartsWording.dropQuestion(part.partition),
                message: String(localized: "Every row in this partition is deleted."),
                confirmButton: String(localized: "Drop")
            )
            guard confirmed else { return }

            guard let storageParts else { return }
            let failureTitle = StoragePartsWording.dropFailed(part.partition)
            guard let sql = storageParts.dropPartitionStatement(
                table: tableName, database: scope.database, partitionId: part.partitionId
            ) else {
                pane.failure = ErrorPresentation(title: failureTitle, message: Self.unusablePartitionIdMessage)
                return
            }
            guard await run(
                sql,
                description: String(localized: "Drop Partition"),
                progress: StoragePartsWording.dropping(part.partition),
                failureTitle: failureTitle,
                kind: .destructiveQuery
            ) else { return }
            selection.ids.removeAll()
        }
    }

    private func detachSelectedPartition() {
        guard let part = selectedPart() else { return }
        startCommand {
            let confirmed = await AlertHelper.confirm(
                title: StoragePartsWording.detachQuestion(part.partition),
                message: String(localized: "Its rows are kept, but they can’t be read until the partition is attached again."),
                confirmButton: String(localized: "Detach")
            )
            guard confirmed else { return }

            guard let storageParts else { return }
            let failureTitle = StoragePartsWording.detachFailed(part.partition)
            guard let sql = storageParts.detachPartitionStatement(
                table: tableName, database: scope.database, partitionId: part.partitionId
            ) else {
                pane.failure = ErrorPresentation(title: failureTitle, message: Self.unusablePartitionIdMessage)
                return
            }
            guard await run(
                sql,
                description: String(localized: "Detach Partition"),
                progress: StoragePartsWording.detaching(part.partition),
                failureTitle: failureTitle,
                kind: .destructiveQuery
            ) else { return }
            selection.ids.removeAll()
        }
    }

    private static var unusablePartitionIdMessage: String {
        String(localized: "The server reported a partition ID that cannot be used in a statement, so nothing was run.")
    }

    @MainActor
    @discardableResult
    private func run(
        _ sql: String,
        description: String,
        progress: String,
        failureTitle: String,
        kind: OperationKind
    ) async -> Bool {
        let scope = scope
        do {
            let decision = await ExecutionGateProvider.shared.authorize(
                OperationRequest(
                    connectionId: scope.connectionId,
                    databaseType: connection.type,
                    sql: sql,
                    kind: kind,
                    caller: .userInterface,
                    capabilities: .interactiveUser,
                    operationDescription: description
                )
            )
            if let denial = decision.denialError { throw denial }
            pane.beginJob(progress)
            _ = try await DatabaseManager.shared.withScopedDriver(
                scope: scope,
                route: DatabaseManager.shared.schemaChangeRoute(for: scope),
                cancellation: .protectedWrite
            ) { driver in
                try await driver.execute(query: sql)
            }
        } catch {
            let failure = GatedOperationFailure(error)
            if failure.reportsFailure {
                Self.logger.error("\(description, privacy: .public) failed: \(error.publicLogShape, privacy: .public)")
            }
            pane.actionEnded(failure, title: failureTitle)
            return false
        }
        if kind != .maintenance {
            CatalogChangeService.post(
                .changed(CatalogChange(connectionId: scope.connectionId, database: scope.database, kinds: .tables))
            )
        }
        await loadParts()
        return true
    }

    private func selectedPart() -> PluginStoragePart? {
        Self.selectedPart(of: selection.ids, in: pane.parts)
    }

    internal static func selectedPart(of selectedIDs: Set<String>, in parts: [PluginStoragePart]) -> PluginStoragePart? {
        guard selectedIDs.count == 1, let selectedId = selectedIDs.first else { return nil }
        return parts.first { $0.name == selectedId }
    }

    // MARK: - Data Loading

    private func loadPartsIfNeeded() async {
        guard loadedToken != reloadToken else { return }
        await loadParts()
    }

    private func loadParts() async {
        let token = reloadToken
        pane.beginLoad()

        let scope = scope
        let tableName = tableName
        do {
            let parts = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
                guard let storageParts = driver.plugin as? any PluginStorageParts else {
                    throw DatabaseError.unsupportedOperation
                }
                return try await storageParts.fetchStorageParts(table: tableName, database: scope.database)
            }
            guard !Task.isCancelled else { return }
            selection.ids = []
            pane.finishLoad(parts)
            loadedToken = token
        } catch {
            guard !Task.isCancelled else { return }
            Self.logger.error("Failed to load parts: \(error.publicLogShape, privacy: .public)")
            pane.failLoad(error.localizedDescription)
        }
    }
}
