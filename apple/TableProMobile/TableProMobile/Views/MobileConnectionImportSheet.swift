import SwiftUI
import TableProImport
import TableProModels
import UniformTypeIdentifiers

struct MobileConnectionImportSheet: View {
    let fileURL: URL
    var onImported: ((ImportOutcome) -> Void)?

    @Environment(AppState.self) private var appState
    @Environment(\.dismiss) private var dismiss

    @State private var chosenURL: URL?
    @State private var isChoosingFile = false
    // Counts up with each file chosen, so the same one is read again too.
    @State private var fileReads = 0
    @State private var phase: Phase = .loading
    @State private var review: Review?
    @State private var encryptedData: Data?
    @State private var passphrase = ""
    @State private var passphraseError: String?
    @State private var isDecrypting = false
    @State private var isImporting = false

    private enum Phase: Equatable {
        case loading
        case passphrase
        case review
        case failed(Failure)
    }

    private struct Failure: Equatable {
        let message: String
        // Another file helps only when this one was the problem, not the library it goes into.
        let isInFile: Bool
    }

    struct Review {
        let preview: ImportPreview
        var selection: ImportSelection
        // `targetProjectId` is where a connection lands when the file names no project for it. It is asked
        // for on every plan, since a sync can delete the active project under the open sheet.
        func plan(targetProjectId: UUID?) -> ImportPlan {
            ImportPlanner.plan(preview, selection: selection, targetProjectId: targetProjectId)
        }

        func pickedRows(_ statuses: [BundleRef: QueryStatus]) -> Set<ImportRowID> {
            let connections = preview.connections.map(\.ref).filter { selection.resolution(for: $0) != nil }
            let queries = preview.queries.map(\.ref).filter { statuses[$0]?.isIncluded == true }
            return Set(connections.map(ImportRowID.connection)).union(queries.map(ImportRowID.query))
        }

        // Only what changed is written. A query left out because its connection is not picked keeps the choice it had
        // for when that connection is picked again.
        mutating func pick(_ rows: Set<ImportRowID>, from shown: Set<ImportRowID>) {
            let changed = rows.symmetricDifference(shown)
            for ref in preview.connections.map(\.ref) where changed.contains(.connection(ref)) {
                selection.setSelected(rows.contains(.connection(ref)), connection: ref, in: preview)
            }
            for ref in preview.queries.map(\.ref) where changed.contains(.query(ref)) {
                selection.setIncluded(rows.contains(.query(ref)), query: ref)
            }
        }
    }

    nonisolated enum ImportRowID: Hashable, Sendable {
        case connection(BundleRef)
        case query(BundleRef)
    }

    nonisolated private enum FileContents: Sendable {
        case encrypted(Data)
        case bundle(ConnectionBundle)
        case unreadable(String)
    }

    var body: some View {
        NavigationStack {
            content
                .navigationTitle(Text("Import Connections"))
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        CancelButton { dismiss() }
                    }
                    ToolbarItem(placement: .confirmationAction) {
                        if phase == .review, let review {
                            if isImporting {
                                ProgressView()
                            } else {
                                Button(String(localized: "Import")) { isImporting = true }
                                    .disabled(review.plan(targetProjectId: appState.activeProjectId).isEmpty)
                            }
                        }
                    }
                }
        }
        .fileImporter(
            isPresented: $isChoosingFile,
            allowedContentTypes: [.tableproConnectionShare],
            allowsMultipleSelection: false
        ) { result in
            guard case .success(let urls) = result, let url = urls.first else { return }
            read(url)
        }
        .task(id: fileReads) { await loadFile() }
        .task(id: isDecrypting) {
            guard isDecrypting else { return }
            await decrypt()
            isDecrypting = false
        }
        .task(id: isImporting) {
            guard isImporting else { return }
            await performImport()
            isImporting = false
        }
    }

    @ViewBuilder
    private var content: some View {
        switch phase {
        case .loading:
            ProgressView().controlSize(.large)
        case .passphrase:
            passphraseView
        case .failed(let failure):
            ContentUnavailableView {
                Label(String(localized: "Can't Import"), systemImage: "exclamationmark.triangle")
            } description: {
                Text(failure.message)
            } actions: {
                if failure.isInFile {
                    Button("Choose Another File") { isChoosingFile = true }
                        .buttonStyle(.borderedProminent)
                }
            }
        case .review:
            if let review {
                reviewList(review)
            }
        }
    }

    private var passphraseView: some View {
        Form {
            Section {
                SecureField(String(localized: "Passphrase"), text: $passphrase)
                    .textContentType(.password)
                    .onSubmit(requestDecryption)
            } header: {
                Text("This file is encrypted")
            } footer: {
                if let passphraseError {
                    Text(passphraseError).foregroundStyle(.red)
                } else {
                    Text("Enter the passphrase to decrypt and import connections.")
                }
            }
            HStack {
                Button(String(localized: "Decrypt"), action: requestDecryption)
                    .disabled(passphrase.isEmpty || isDecrypting)
                if isDecrypting {
                    Spacer()
                    ProgressView()
                }
            }
        }
    }

    private func reviewList(_ review: Review) -> some View {
        let statuses = review.plan(targetProjectId: appState.activeProjectId).queryStatuses
        return List(selection: pickedRows(in: review, statuses: statuses)) {
            Section {
                ForEach(review.preview.connections) { row in
                    connectionRow(row, in: review)
                        .tag(ImportRowID.connection(row.ref))
                        .selectionDisabled(row.resolutions.isEmpty)
                }
            } footer: {
                if IOSConnectionImportService.leavesOutSavedQueries(review.preview) {
                    Text("Saved queries can't be read right now, so they are not imported.")
                }
            }
            if !review.preview.queries.isEmpty {
                Section("Saved Queries") {
                    ForEach(review.preview.queries) { row in
                        MobileImportQueryRow(row: row, status: statuses[row.ref])
                            .tag(ImportRowID.query(row.ref))
                            .selectionDisabled(statuses[row.ref]?.availability != .available)
                    }
                }
            }
        }
        .environment(\.editMode, .constant(.active))
        .disabled(isImporting)
    }

    private func connectionRow(_ row: ConnectionRow, in review: Review) -> some View {
        let isSelected = review.selection.resolution(for: row.ref) != nil
        return HStack(spacing: 12) {
            DatabaseIconView(type: DatabaseType(rawValue: row.settings.type), size: 18)
                .frame(width: 28, height: 28)

            VStack(alignment: .leading, spacing: 2) {
                Text(row.settings.name)
                    .lineLimit(1)
                Text(Self.subtitle(for: row))
                    .font(.caption)
                    .foregroundStyle(Self.needsAttention(row) ? Color.orange : Color.secondary)
                    .lineLimit(1)
            }

            Spacer()

            if isSelected, row.duplicate != nil {
                Picker("", selection: resolutionBinding(for: row, in: review)) {
                    ForEach(review.selection.offeredResolutions(for: row), id: \.self) { resolution in
                        Text(Self.label(for: resolution)).tag(resolution)
                    }
                }
                .pickerStyle(.menu)
                .labelsHidden()
            }
        }
    }

    private static func subtitle(for row: ConnectionRow) -> String {
        if let typeId = row.unsupportedTypeId {
            return String(format: String(localized: "TablePro doesn't support “%@” connections"), typeId)
        }
        if let duplicate = row.duplicate {
            return String(format: String(localized: "Matches “%@”"), duplicate.name)
        }
        if let status = MacOnlyConnection.importStatus(for: row.settings) {
            return status
        }
        // The line the connection list will show, so a file or API-only engine is not shown as a host and port.
        return row.warnings.first ?? ConnectionDetailFormatter.detail(for: DatabaseConnection(importedSettings: row.settings))
    }

    private static func needsAttention(_ row: ConnectionRow) -> Bool {
        row.unsupportedTypeId != nil || row.duplicate != nil
            || MacOnlyConnection.importStatus(for: row.settings) != nil || !row.warnings.isEmpty
    }

    private static func label(for resolution: ConnectionResolution) -> String {
        switch resolution {
        case .add: String(localized: "Add")
        case .addCopy: String(localized: "As Copy")
        case .replace: String(localized: "Replace")
        case .keepExisting: String(localized: "Keep Existing, Add Queries")
        }
    }

    private static func message(for error: any Error) -> String {
        if error is ImportStoreError {
            return String(localized: "TablePro could not read your connection library, so nothing was imported.")
        }
        return error.localizedDescription
    }

    // MARK: - State helpers

    private func pickedRows(in review: Review, statuses: [BundleRef: QueryStatus]) -> Binding<Set<ImportRowID>> {
        let shown = review.pickedRows(statuses)
        return Binding(
            get: { shown },
            set: { self.review?.pick($0, from: shown) }
        )
    }

    private func resolutionBinding(for row: ConnectionRow, in review: Review) -> Binding<ConnectionResolution> {
        Binding(
            get: { self.review?.selection.resolution(for: row.ref) ?? row.resolutions.first ?? .addCopy },
            set: { resolution in
                _ = self.review?.selection.resolve(row.ref, as: resolution, in: review.preview)
            }
        )
    }

    // MARK: - Actions

    private func read(_ url: URL) {
        chosenURL = url
        review = nil
        encryptedData = nil
        passphrase = ""
        passphraseError = nil
        phase = .loading
        fileReads += 1
    }

    private func loadFile() async {
        guard phase == .loading else { return }
        switch await Self.readFile(at: chosenURL ?? fileURL) {
        case .encrypted(let data):
            encryptedData = data
            phase = .passphrase
        case .bundle(let bundle):
            await showReview(of: bundle)
        case .unreadable(let message):
            phase = .failed(Failure(message: message, isInFile: true))
        }
    }

    private func requestDecryption() {
        guard !passphrase.isEmpty, !isDecrypting else { return }
        passphraseError = nil
        isDecrypting = true
    }

    private func decrypt() async {
        guard let data = encryptedData, !passphrase.isEmpty else { return }
        do {
            let bundle = try await ConnectionBundleCodec.decode(data, passphrase: passphrase)
            try Task.checkCancellation()
            await showReview(of: bundle)
        } catch is CancellationError {
            return
        } catch {
            passphrase = ""
            // Only a failed decryption can be fixed by another passphrase; a file that decrypts but cannot be read cannot.
            guard case .decryptionFailed? = error as? ConnectionBundleError else {
                phase = .failed(Failure(message: error.localizedDescription, isInFile: true))
                return
            }
            passphraseError = error.localizedDescription
        }
    }

    private func showReview(of bundle: ConnectionBundle) async {
        do {
            let preview = try await IOSConnectionImportService.preview(
                of: bundle,
                fileName: (chosenURL ?? fileURL).lastPathComponent,
                appState: appState
            )
            review = Review(preview: preview, selection: .defaults(for: preview))
            phase = .review
        } catch {
            phase = .failed(Failure(message: Self.message(for: error), isInFile: !(error is ImportStoreError)))
        }
    }

    private func performImport() async {
        guard let review else { return }
        let outcome = await IOSConnectionImportService.apply(
            review.plan(targetProjectId: appState.activeProjectId),
            appState: appState,
            secureStore: appState.secureStore
        )
        if outcome.failure != nil, !outcome.importedAnything {
            phase = .failed(Failure(message: MobileImportOutcomeMessage(outcome).message, isInFile: false))
            return
        }
        onImported?(outcome)
        dismiss()
    }

    @concurrent
    nonisolated private static func readFile(at url: URL) async -> FileContents {
        let accessing = url.startAccessingSecurityScopedResource()
        defer { if accessing { url.stopAccessingSecurityScopedResource() } }
        do {
            let data = try Data(contentsOf: url)
            if ConnectionBundleCodec.isEncrypted(data) {
                return .encrypted(data)
            }
            return .bundle(try ConnectionBundleCodec.decode(data))
        } catch {
            return .unreadable(error.localizedDescription)
        }
    }
}
