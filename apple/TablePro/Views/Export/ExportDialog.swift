import AppKit
import os
import SwiftUI
import TableProPluginKit
import UniformTypeIdentifiers

struct ExportDialog: View {
    @ObservedObject private var pluginManager = PluginManager.shared
    @ObservedObject private var registryClient = RegistryClient.shared
    private static let logger = Logger(subsystem: "com.TablePro", category: "ExportDialog")

    @Binding var isPresented: Bool
    let mode: ExportMode
    var sidebarTables: [TableInfo] = []
    var initialFormatId: String?
    var sheetWork: SheetWorkScope?

    // MARK: - State

    @State private var config = ExportConfiguration()
    @State private var databaseItems: [ExportDatabaseItem] = []
    @State private var isLoading = true
    @State private var loadFailure: String?
    @State private var phase: Phase = .form
    @State private var suppressesSuccess = false
    @State private var exportStartedAt: ContinuousClock.Instant?
    @State private var exportedFileURL: URL?
    @State private var settingsSnapshot: PluginSettingsSnapshot?
    @State private var exportSucceeded = false

    private enum Phase {
        case form
        case installing(PluginInstallRun)
        case running
        case finished(TransferResult)
    }

    // Lets a format switch tell whether the tree it holds answers for the new format without another load.
    @State private var loadedObjectKinds: Set<PluginExportObjectKind> = []
    @State private var formatReconciliation: Task<Void, Never>?

    // Bumped per reload, so a container read started against the old tree cannot land in the new one.
    @State private var treeGeneration = 0

    // A second ask for a container being read, from a profile or an expansion, waits for that read.
    @State private var objectReads: [UUID: ObjectRead] = [:]

    private struct ObjectRead {
        let generation: Int
        let task: Task<Void, Never>
    }

    @State private var dataSourceScopeId: String?

    @State private var profiles: [ExportProfile] = []
    @State private var profileName = ""
    @State private var isNamingProfile = false
    @State private var profileApplication = 0

    // Alerts and panels go on this sheet's window, not `NSApp.keyWindow`, which can be a closing sheet (#2314).
    @State private var hostWindow: NSWindow?

    // MARK: - User Preferences

    @AppStorage("hideExportSuccessDialog", store: AppStorageEnvironment.shared.defaults) private var hideSuccessDialog = false

    // MARK: - Export Service

    @State private var exportService: ExportService?
    // Stands in for the sheet until the lease hands over a driver and the real service exists.
    @StateObject private var waitingService = ExportService()
    @State private var run = ExportRun()

    // MARK: - Mode Helpers

    private var connection: DatabaseConnection? {
        mode.connection
    }

    private var databaseType: DatabaseType {
        DatabaseType(rawValue: mode.formatDatabaseTypeId)
    }

    private var exportsSingleResult: Bool {
        !mode.listsDatabaseObjects
    }

    private var dataSourceRequest: DataSourceExportRequest? {
        guard case .dataSource(let request) = mode else { return nil }
        return request
    }

    private var selectedDataSourceScope: DataSourceExportScope? {
        dataSourceRequest?.scope(withId: dataSourceScopeId)
    }

    private var singleResultRowCount: Int? {
        switch mode {
        case .queryResults(_, let tableRows, _, _):
            return tableRows.count
        case .dataSource:
            return selectedDataSourceScope?.rowCount
        case .tables, .streamingQuery:
            return nil
        }
    }

    private var preselection: ExportPreselection {
        if case .tables(_, let preselection) = mode {
            return preselection
        }
        return .tables(names: [], scope: nil)
    }

    private var isExporting: Bool {
        if case .running = phase { return true }
        return false
    }

    // MARK: - Body

    // A ZStack, not a Group, whose modifiers reach each phase view: a phase switch must not run onDisappear.
    var body: some View {
        ZStack {
            switch phase {
            case .form:
                formView
            case .installing(let install):
                PluginInstallProgressSheet(install: install)
            case .running:
                ExportProgressSheet(service: exportService ?? waitingService, fileName: config.fileName) {
                    run.stop()
                }
            case .finished(let result):
                resultView(result)
            }
        }
        .background {
            WindowAccessor { window in
                hostWindow = window
            }
        }
        .onAppear {
            let available = availableFormats
            if let initialFormatId, available.contains(where: { type(of: $0).formatId == initialFormatId }) {
                config.formatId = initialFormatId
            } else if let lastFormatId = TransferDialogStorage.shared.loadLastExportFormatId(),
                      available.contains(where: { type(of: $0).formatId == lastFormatId }) {
                config.formatId = lastFormatId
            } else if !available.contains(where: { type(of: $0).formatId == config.formatId }),
                      let first = available.first {
                config.formatId = type(of: first).formatId
            }
            captureSettingsSnapshot()
            dataSourceScopeId = dataSourceRequest?.initialScope?.id
            if case .tables(let connection, _) = mode {
                profiles = ExportProfileStorage.shared.profiles(for: connection.id)
            }
        }
        .onDisappear {
            if !exportSucceeded {
                restoreSettingsSnapshot()
            }
        }
        // Stop and the install's Cancel own Escape while they show.
        .onExitCommand {
            switch phase {
            case .form:
                isPresented = false
            case .installing, .running:
                break
            case .finished:
                closeFromResult()
            }
        }
        .task {
            guard case .tables(let connection, _) = mode else {
                if let suggestedFileName = mode.suggestedFileName {
                    config.fileName = suggestedFileName
                }
                isLoading = false
                return
            }
            populateFromSidebarTables(of: connection)
            await loadDatabaseItems(of: connection)
        }
    }

    private var formView: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                if !exportsSingleResult {
                    tableSelectionView
                        .frame(minWidth: leftPanelWidth, maxWidth: .infinity)

                    Divider()
                }

                exportOptionsView
                    .frame(width: Self.optionsPanelWidth)
            }
            .frame(minHeight: 320, idealHeight: 420, maxHeight: .infinity)

            Divider()

            footerView
        }
        .frame(
            minWidth: dialogWidth,
            idealWidth: dialogWidth,
            maxWidth: exportsSingleResult ? dialogWidth : .infinity
        )
        .background(Color(nsColor: .windowBackgroundColor))
    }

    @ViewBuilder
    private func resultView(_ result: TransferResult) -> some View {
        if result.returnsToForm {
            TransferResultView(result, onBack: { phase = .form }, onDone: { closeFromResult() })
        } else {
            TransferResultView(result, onDone: { closeFromResult() }) {
                if result.outcome == .succeeded {
                    Toggle("Do not show this again", isOn: $suppressesSuccess)
                        .toggleStyle(.checkbox)
                }
            } actions: {
                Button("Show in Finder") {
                    openContainingFolder()
                    closeFromResult()
                }
            }
        }
    }

    private func closeFromResult() {
        if suppressesSuccess {
            hideSuccessDialog = true
        }
        isPresented = false
    }

    // MARK: - Plugin Helpers

    private var availableFormats: [any ExportFormatPlugin] {
        ExportFormatCatalog.available(
            pluginManager.allExportPlugins(),
            forDatabaseTypeId: mode.formatDatabaseTypeId,
            listsDatabaseObjects: mode.listsDatabaseObjects,
            columnsAreSampled: databaseType.columnsAreSampled
        )
    }

    private var availableFormatIds: [String] {
        availableFormats.map { type(of: $0).formatId }
    }

    private var currentPlugin: (any ExportFormatPlugin)? {
        pluginManager.exportPlugin(forFormat: config.formatId)
    }

    private var formatsToOffer: [InstallableExportFormat] {
        let installed = Set(pluginManager.allExportPlugins().map { type(of: $0).formatId })
        return ExportFormatCatalog.notInstalled(installedFormatIds: installed, manifest: registryClient.manifest)
    }

    private static func offerTag(for format: InstallableExportFormat) -> String {
        "install:\(format.formatId)"
    }

    // Choosing an offered format asks to install it and keeps the current format until it lands.
    private var formatSelection: Binding<String> {
        Binding(
            get: { config.formatId },
            set: { newValue in
                guard let format = formatsToOffer.first(where: { Self.offerTag(for: $0) == newValue }) else {
                    selectFormat(newValue)
                    return
                }
                Task { await installOfferedFormat(format) }
            }
        )
    }

    @MainActor
    private func installOfferedFormat(_ format: InstallableExportFormat) async {
        guard case .form = phase,
              await PluginInstallPrompt.confirmInstall(format, window: hostWindow)
        else { return }
        let install = PluginInstallRun(pluginName: format.displayName)
        phase = .installing(install)
        let installed = await PluginInstallPrompt.run(
            install,
            window: hostWindow,
            onEnd: { phase = .form },
            PluginInstallPrompt.install(format)
        )
        guard installed, let plugin = pluginManager.exportPlugin(forFormat: format.formatId) else { return }
        if let settable = plugin as? any SettablePluginDiscoverable {
            settingsSnapshot?.include(settable)
        }
        selectFormat(format.formatId)
    }

    // One path for every format change, so a profile can wait for the reset and reload instead of racing it.
    @discardableResult
    private func selectFormat(_ formatId: String) -> Task<Void, Never>? {
        guard formatId != config.formatId else { return formatReconciliation }
        config.formatId = formatId
        resetOptionValues()
        let reconciliation = Task { await reconcileObjectKindsForFormat() }
        formatReconciliation = reconciliation
        return reconciliation
    }

    private var optionLayout: ExportOptionLayout {
        guard let plugin = currentPlugin else { return .none }
        let pluginType = type(of: plugin)
        return ExportOptionLayout(
            columns: pluginType.perTableOptionColumns,
            defaultValues: plugin.defaultTableOptionValues(),
            readsRows: !ExportFormatCatalog.writesStructureOnly(plugin)
        ) { columnId, kind in
            pluginType.supportsOption(columnId: columnId, for: kind)
        }
    }

    // MARK: - Layout Constants

    /// The options column is an inspector: it holds one control per option and gains nothing from
    /// being wider. The tree beside it takes every point the user drags the sheet out to.
    private static let optionsPanelWidth: CGFloat = 280

    private var leftPanelWidth: CGFloat {
        guard let plugin = currentPlugin else { return 240 }
        return type(of: plugin).perTableOptionColumns.isEmpty ? 240 : 380
    }

    private var dialogWidth: CGFloat {
        exportsSingleResult ? Self.optionsPanelWidth : leftPanelWidth + Self.optionsPanelWidth
    }

    // MARK: - Table Selection View

    private var tableSelectionView: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Items")
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(.secondary)

                Spacer()
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .background(Color(nsColor: .windowBackgroundColor))

            Divider()

            if isLoading {
                VStack {
                    Spacer()
                    ProgressView()
                        .controlSize(.small)
                    Text("Loading databases…")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .padding(.top, 8)
                    Spacer()
                }
            } else if let loadFailure, databaseItems.isEmpty {
                UnavailableStateView {
                    Label(String(localized: "Couldn't Load Tables"), systemImage: "exclamationmark.triangle")
                } description: {
                    Text(verbatim: loadFailure)
                } actions: {
                    Button(String(localized: "Try Again")) {
                        retryLoad()
                    }
                }
                .frame(minHeight: 300, maxHeight: .infinity)
            } else if databaseItems.isEmpty {
                VStack(spacing: 8) {
                    Spacer()
                    Image(systemName: "tray")
                        .font(.largeTitle)
                        .foregroundStyle(.tertiary)
                    Text("No tables found")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                    Spacer()
                }
                .frame(minHeight: 300, maxHeight: .infinity)
            } else {
                // A failed reload keeps the tree it had and says so above it.
                if let loadFailure {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        NoticeLabel(String(format: String(localized: "Couldn't load tables: %@"), loadFailure))
                            .font(.subheadline)
                        Spacer(minLength: 0)
                        Button(String(localized: "Try Again")) {
                            retryLoad()
                        }
                        .controlSize(.small)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    Divider()
                }
                ExportObjectTreeView(
                    databaseItems: $databaseItems,
                    formatId: config.formatId,
                    options: optionLayout,
                    databaseType: databaseType,
                    loadColumns: { await columnNames(for: $0) },
                    onNeedsObjects: { databaseID in
                        Task { await loadUnloadedObjects(databaseID: databaseID) }
                    }
                )
                .frame(minHeight: 300, maxHeight: .infinity)
            }
        }
    }

    // A profile naming objects the database no longer holds says how many it still matches.
    private var profileMenu: some View {
        Menu {
            if profiles.isEmpty {
                Text("No saved selections")
            }
            ForEach(profiles) { profile in
                Button {
                    Task { await applyProfile(profile) }
                } label: {
                    Text(profileLabel(profile))
                }
            }
            Divider()
            Button("Save Selection…") { isNamingProfile = true }
                .disabled(selectedObjects.isEmpty)
            if !profiles.isEmpty {
                Menu("Delete") {
                    ForEach(profiles) { profile in
                        Button(profile.name) {
                            deleteProfile(profile)
                        }
                    }
                }
            }
        } label: {
            Text("Saved Selections")
        }
        .fixedSize()
        .accessibilityIdentifier("export-saved-selections")
        .popover(isPresented: $isNamingProfile, arrowEdge: .top) {
            VStack(alignment: .leading, spacing: 10) {
                Text("Name this selection")
                    .font(.headline)
                TextField("Nightly tables", text: $profileName)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 220)
                HStack {
                    Spacer()
                    Button("Cancel") { isNamingProfile = false }
                    Button("Save") { saveProfile() }
                        .keyboardShortcut(.defaultAction)
                        .disabled(profileName.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
            .padding(14)
        }
    }

    private func profileLabel(_ profile: ExportProfile) -> String {
        let matched = databaseItems.presentEntryCount(of: profile)
        guard matched < profile.entries.count else { return profile.name }
        return String(
            format: String(localized: "%1$@ (%2$lld of %3$lld still present)"),
            profile.name,
            Int64(matched),
            Int64(profile.entries.count)
        )
    }

    /// A profile can name objects of a kind a collapsed schema has not read yet, so those schemas
    /// are read before it is matched against the tree.
    @MainActor
    private func applyProfile(_ profile: ExportProfile) async {
        profileApplication &+= 1
        let application = profileApplication
        let reconcile = availableFormatIds.contains(profile.formatId)
            ? selectFormat(profile.formatId)
            : formatReconciliation
        let formatId = config.formatId
        await reconcile?.value
        let named = Set(profile.entries.map(\.container))
        for item in databaseItems where item.hasUnloadedObjects && named.contains(item.name) {
            guard application == profileApplication else { return }
            await loadUnloadedObjects(databaseID: item.id)
        }
        // A profile or a format picked while this one waited for its reads is the user's latest choice.
        guard application == profileApplication, formatId == config.formatId else { return }
        databaseItems = databaseItems.applyingProfile(profile, layout: optionLayout, databaseType: databaseType)
    }

    private func saveProfile() {
        let trimmed = profileName.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, let connection else { return }
        let profile = ExportProfileStorage.makeProfile(
            name: trimmed, formatId: config.formatId, databases: databaseItems)
        ExportProfileStorage.shared.save(profile, for: connection.id)
        profiles = ExportProfileStorage.shared.profiles(for: connection.id)
        profileName = ""
        isNamingProfile = false
    }

    private func deleteProfile(_ profile: ExportProfile) {
        guard let connection else { return }
        ExportProfileStorage.shared.delete(id: profile.id, for: connection.id)
        profiles = ExportProfileStorage.shared.profiles(for: connection.id)
    }

    // MARK: - Export Options View

    private var exportOptionsView: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 12) {
                if let dataSourceRequest {
                    Text(dataSourceRequest.title)
                        .font(.headline)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: .infinity, alignment: .center)
                }

                if availableFormats.isEmpty && formatsToOffer.isEmpty {
                    HStack {
                        Spacer()
                        Text("No export formats available.")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                        Spacer()
                    }
                } else {
                    HStack {
                        Spacer()

                        Picker(String(localized: "Format"), selection: formatSelection) {
                            ForEach(availableFormatIds, id: \.self) { formatId in
                                if let plugin = pluginManager.exportPlugin(forFormat: formatId) {
                                    Text(type(of: plugin).formatDisplayName).tag(formatId)
                                }
                            }
                            let offered = formatsToOffer
                            if !offered.isEmpty {
                                Divider()
                                ForEach(offered, id: \.formatId) { format in
                                    Text(String(format: String(localized: "Install %@…"), format.displayName))
                                        .tag(Self.offerTag(for: format))
                                }
                            }
                        }
                        .labelsHidden()

                        Spacer()
                    }

                    if let plugin = currentPlugin {
                        let description = ExportFormatCatalog.description(for: plugin)
                        if !description.isEmpty {
                            Text(description)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        }
                    }
                }

                if let dataSourceRequest, dataSourceRequest.scopes.count > 1 {
                    Picker(String(localized: "Rows"), selection: $dataSourceScopeId) {
                        ForEach(dataSourceRequest.scopes) { scope in
                            Text(scope.title).tag(Optional(scope.id))
                        }
                    }
                    .pickerStyle(.radioGroup)
                }

                VStack(spacing: 2) {
                    if case .streamingQuery = mode {
                        Text("All rows")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    } else if exportsSingleResult {
                        if let singleResultRowCount {
                            Text("^[\(singleResultRowCount) row](inflect: true) to export")
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        }
                    } else {
                        Text("^[\(exportableCount) table](inflect: true) to export")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)

                        if let plugin = currentPlugin, !type(of: plugin).perTableOptionColumns.isEmpty, exportableCount < selectedCount {
                            NoticeLabel(
                                String(format: String(localized: "%lld skipped (no options)"), Int64(selectedCount - exportableCount))
                            )
                            .font(.subheadline)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .center)
            }
            .padding(.horizontal, 16)
            .padding(.top, 16)
            .padding(.bottom, 12)

            Divider()

            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if let settable = currentPlugin as? any SettablePluginDiscoverable,
                       let optionsView = settable.settingsView() {
                        optionsView

                        HStack {
                            Spacer()
                            Button("Reset to Defaults") {
                                resetCurrentFormatSettings()
                            }
                            .buttonStyle(.borderless)
                            .font(.callout)
                        }
                        .padding(.top, 8)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
            }

            Spacer(minLength: 0)
        }
    }

    // MARK: - Footer

    private var footerView: some View {
        DialogFooter {
            if !exportsSingleResult {
                profileMenu
            }
        } actions: {
            Button("Cancel") {
                isPresented = false
            }
            .disabled(isExporting)

            Button("Export…") {
                run.task = Task {
                    await performExport()
                }
            }
            .buttonStyle(.borderedProminent)
            .keyboardShortcut(.defaultAction)
            .disabled(isExportDisabled)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
    }

    // MARK: - Computed Properties

    private var selectedCount: Int {
        databaseItems.reduce(0) { $0 + $1.selectedCount }
    }

    private var selectedObjects: [ExportObjectItem] {
        databaseItems.flatMap { $0.selectedObjects }
    }

    private var exportableObjects: [ExportObjectItem] {
        let objects = selectedObjects
        guard let plugin = currentPlugin else { return objects }
        return objects.filter { plugin.isExportable(optionValues: $0.optionValues, kind: $0.kind) }
    }

    /// The kinds the chosen format can write, narrowed to the kinds a driver can actually list. A
    /// format that declares none of its own receives tables and views, which is what every format
    /// written before object scope expects.
    private var supportedObjectKinds: Set<PluginExportObjectKind> {
        guard let plugin = currentPlugin else { return [.table, .view] }
        return Set(type(of: plugin).supportedObjectKinds)
            .intersection(ExportObjectLoader.loadableKinds)
    }

    private var exportableCount: Int {
        exportableObjects.count
    }

    private var fileExtension: String {
        currentPlugin?.currentFileExtension ?? config.formatId
    }

    private var isExportDisabled: Bool {
        if isExporting || availableFormats.isEmpty || databaseItems.contains(where: \.isLoadingObjects) {
            return true
        }
        switch mode {
        case .streamingQuery:
            return false
        case .queryResults:
            return singleResultRowCount == 0
        case .dataSource:
            return selectedDataSourceScope == nil || singleResultRowCount == 0
        case .tables:
            return exportableCount == 0
        }
    }

    /// A format change changes which object kinds can be written. Kinds the new format cannot
    /// write are dropped from the tree, and a format that reaches further than the last load did is
    /// what makes a reload worth its round trips.
    @MainActor
    private func reconcileObjectKindsForFormat() async {
        guard case .tables(let connection, _) = mode else { return }
        switch ExportKindReconciliation.next(loadedKinds: loadedObjectKinds, wanted: supportedObjectKinds) {
        case .unchanged:
            return
        case .narrowed(let kinds):
            databaseItems = databaseItems.narrowed(to: kinds)
            loadedObjectKinds = kinds
        case .reload:
            await loadDatabaseItems(of: connection)
        }
    }

    private func resetOptionValues() {
        databaseItems = normalizedForCurrentFormat(
            databaseItems.resettingOptionValues(to: optionLayout.defaultValues))
    }

    private func normalizedForCurrentFormat(_ items: [ExportDatabaseItem]) -> [ExportDatabaseItem] {
        items.normalized(for: optionLayout)
    }

    // MARK: - Actions

    private func captureSettingsSnapshot() {
        settingsSnapshot = PluginSettingsSnapshot(
            plugins: availableFormats.compactMap { $0 as? any SettablePluginDiscoverable }
        )
    }

    private func restoreSettingsSnapshot() {
        settingsSnapshot?.restore()
        settingsSnapshot = nil
    }

    private func resetCurrentFormatSettings() {
        guard let settable = currentPlugin as? any SettablePluginDiscoverable else { return }
        settable.resetSettingsToDefaults()
        settingsSnapshot?.recapture(settable)
    }

    private func recordSuccessfulExport() {
        exportSucceeded = true
        TransferDialogStorage.shared.saveLastExportFormatId(config.formatId)
        settingsSnapshot = nil
        reportExportFinished(.succeeded(OperationSummary(fileURL: exportedFileURL)))
    }

    private func reportExportFinished(_ outcome: OperationOutcome) {
        guard let startedAt = exportStartedAt else { return }
        exportStartedAt = nil
        guard let connection else { return }
        OperationCompletionReporter.shared.report(
            OperationCompletion(
                kind: .dataExport,
                owner: .connection(connection.id),
                connectionId: connection.id,
                connectionName: connection.name,
                databaseName: exportScope?.database,
                elapsed: startedAt.duration(to: .now),
                outcome: outcome
            )
        )
    }

    /// The sidebar lists exactly what the export scope already points at, so the rows carry
    /// no qualifier. Naming the database here would reach the export data source as a schema
    /// on the engines that group by schema, which is a different container.
    private func populateFromSidebarTables(of connection: DatabaseConnection) {
        guard !sidebarTables.isEmpty else { return }
        /// These rows are the sidebar's, so they belong to the database being browsed. When the
        /// dialog is scoped somewhere else they are the wrong tables under the right name, and a
        /// failed load would leave them on screen looking like that database's contents.
        guard preselection.scopedDatabase == nil else { return }
        let dbName = connection.database
        /// The preload can only build a database-shaped container, so a preselection scoped to a
        /// schema is evaluated against the wrong one here and records every row unselected. The
        /// snapshot it leaves is keyed by bare container name, so a database and a schema that
        /// share one, `app` and `app`, then restore that stale answer over the real preselection.
        guard preselection.scope(covers: .database(dbName)) else { return }
        // Sequences arrive with the tree, as sequences where the format writes them.
        let objectItems = sidebarTables.filter { $0.type != .sequence }.map { table in
            let kind = PluginExportObjectKind.from(tableType: table.type.rawValue)
            return ExportObjectItem(
                name: table.name,
                databaseName: "",
                kind: kind,
                isSelected: preselection.selects(
                    object: table.name,
                    kind: kind,
                    inContainer: .database(dbName),
                    isCurrentContainer: true
                )
            )
        }
        let item = ExportDatabaseItem(
            name: dbName.isEmpty ? "Tables" : dbName,
            title: dbName.isEmpty ? nil : DatabaseEndpoint.label(for: dbName, type: connection.type),
            objects: objectItems,
            isExpanded: true
        )
        databaseItems = normalizedForCurrentFormat([item])
        isLoading = false
    }

    @MainActor
    private func loadDatabaseItems(of connection: DatabaseConnection) async {
        let priorRows = ExportTreeBuilder.snapshots(of: databaseItems)
        let kinds = supportedObjectKinds
        do {
            let items = try await treeBuilder(for: connection).build(priorRows: priorRows)
            loadFailure = nil
            loadedObjectKinds = kinds
            treeGeneration += 1
            databaseItems = normalizedForCurrentFormat(items.adoptingIdentities(of: databaseItems))
            isLoading = false
            applyDefaultFileName(for: connection)
            // The format changed while this read ran, and its reconcile had no tree to work on yet.
            if kinds != supportedObjectKinds {
                await reconcileObjectKindsForFormat()
            }
        } catch is CancellationError {
            isLoading = false
        } catch {
            // A dismissed dialog cancels this task, and a driver may report that as its own error type.
            guard !Task.isCancelled else {
                isLoading = false
                return
            }
            isLoading = false
            loadFailure = error.localizedDescription
        }
    }

    private func retryLoad() {
        guard case .tables(let connection, _) = mode else { return }
        loadFailure = nil
        isLoading = databaseItems.isEmpty
        Task { await loadDatabaseItems(of: connection) }
    }

    private var metadataReader: ExportDriverMetadataReader {
        ExportDriverMetadataReader(scope: exportScope)
    }

    /// A saved selection names its schemas on purpose, so the sidebar's schema filter must not make
    /// it report its objects as gone.
    private func treeBuilder(for connection: DatabaseConnection) -> ExportTreeBuilder {
        let savedContainers = ExportProfileStorage.shared.profiles(for: connection.id)
            .flatMap { $0.entries.map(\.container) }
        return ExportTreeBuilder(
            connection: connection,
            exportDatabaseName: exportDatabaseName,
            preselection: preselection,
            supportedObjectKinds: supportedObjectKinds,
            schemaFilter: SidebarSchemaFilter().keptSchemas(connectionId: connection.id, database: exportDatabaseName) ?? [],
            pinnedSchemas: Set(savedContainers + [exportScope?.schema].compactMap { $0 }),
            reader: metadataReader
        )
    }

    @MainActor
    private func loadUnloadedObjects(databaseID: UUID) async {
        if let running = objectReads[databaseID], running.generation == treeGeneration {
            await running.task.value
            return
        }
        guard let connection,
              let index = databaseItems.firstIndex(where: { $0.id == databaseID }),
              databaseItems[index].hasUnloadedObjects
        else { return }
        let generation = treeGeneration
        let item = databaseItems[index]
        let builder = treeBuilder(for: connection)
        databaseItems[index].isLoadingObjects = true
        let task = Task {
            let loaded = await builder.loadUnloadedObjects(of: item)
            mergeUnloadedObjects(loaded, databaseID: databaseID, generation: generation)
        }
        objectReads[databaseID] = ObjectRead(generation: generation, task: task)
        await task.value
        if objectReads[databaseID]?.generation == generation {
            objectReads[databaseID] = nil
        }
    }

    /// A container the read found nothing in is dropped, the rule the tree is built with.
    @MainActor
    private func mergeUnloadedObjects(_ loaded: [ExportObjectItem], databaseID: UUID, generation: Int) {
        guard generation == treeGeneration,
              let index = databaseItems.firstIndex(where: { $0.id == databaseID })
        else { return }
        guard let merged = databaseItems[index].mergingLoadedObjects(loaded, layout: optionLayout) else {
            databaseItems.remove(at: index)
            return
        }
        databaseItems[index] = merged
    }

    private func applyDefaultFileName(for connection: DatabaseConnection) {
        if let name = preselection.defaultFileName(database: connection.database, type: connection.type) {
            config.fileName = name
        }
    }

    private func columnNames(for object: ExportObjectItem) async -> [String] {
        guard object.kind.carriesRows else { return [] }
        return await metadataReader.columnNames(
            table: object.name,
            schema: object.databaseName.isEmpty ? nil : object.databaseName
        )
    }

    @MainActor
    private func performExport() async {
        guard let window = hostWindow else {
            Self.logger.warning("No host window captured, cannot present the file panel")
            return
        }

        let savePanel = NSSavePanel()
        savePanel.canCreateDirectories = true
        savePanel.showsTagField = false

        let ext = fileExtension
        if ext.contains(".") {
            let lastComponent = ext.components(separatedBy: ".").last ?? ext
            savePanel.allowedContentTypes = [UTType(filenameExtension: lastComponent) ?? .data]
            savePanel.nameFieldStringValue = "\(config.fileName).\(ext)"
        } else {
            let utType = UTType(filenameExtension: ext) ?? .plainText
            savePanel.allowedContentTypes = [utType]
            savePanel.nameFieldStringValue = config.fullFileName
        }

        let formatName = currentPlugin.map { type(of: $0).formatDisplayName } ?? config.formatId.uppercased()
        savePanel.message = savePanelMessage(formatName: formatName)

        let response = await savePanel.presentAsSheet(for: window)
        guard response == .OK, let url = savePanel.url else { return }

        if exportsSingleResult {
            await startQueryResultsExport(to: url)
        } else {
            await startExport(to: url)
        }
    }

    /// Counts pick between an explicit singular and plural key. Automatic grammar agreement is a
    /// SwiftUI `Text` facility: `String(localized:)` returns `^[table](inflect: true)` verbatim.
    private func savePanelMessage(formatName: String) -> String {
        if case .streamingQuery = mode {
            return String(format: String(localized: "Export query results to %@"), formatName)
        }
        let knownCount = exportsSingleResult ? singleResultRowCount : exportableCount
        guard let count = knownCount else {
            let subject = dataSourceRequest?.title ?? config.fileName
            return String(format: String(localized: "Export %1$@ to %2$@"), subject, formatName)
        }
        let template: String
        if exportsSingleResult {
            template = count == 1
                ? String(localized: "Export %1$lld row to %2$@")
                : String(localized: "Export %1$lld rows to %2$@")
        } else {
            template = count == 1
                ? String(localized: "Export %1$lld table to %2$@")
                : String(localized: "Export %1$lld tables to %2$@")
        }
        return String(format: template, Int64(count), formatName)
    }

    /// The database this dialog exports from. Its connection carries the database the sheet
    /// was opened against, and `resolvedScope` falls back to where the user is browsing when
    /// that connection has no database of its own.
    private var exportScope: DatabaseScope? {
        guard let connection else { return nil }
        return DatabaseManager.shared.resolvedScope(database: connection.database, schema: nil, for: connection.id)
    }

    /// The name of that database, for the container refs the preselection is matched against.
    private var exportDatabaseName: String {
        exportScope?.database ?? connection?.database ?? ""
    }

    private func showExportError(_ error: Error) {
        reportExportFinished(.failed(reason: error.localizedDescription))
        phase = .finished(TransferResult(
            outcome: .failed,
            title: String(localized: "Export Error"),
            message: error.localizedDescription
        ))
    }

    @MainActor
    private func startExport(to url: URL) async {
        guard let scope = exportScope, let connection else {
            showExportError(ExportError.notConnected)
            return
        }
        let route = DatabaseManager.shared.executionRoute(for: scope)

        beginExport(to: url)
        defer { endRunningWork() }

        do {
            try await DatabaseManager.shared.withScopedDriver(
                scope: scope,
                route: route,
                workload: .bulk,
                cancellation: .untracked
            ) { driver in
                try await runTableExport(on: driver, databaseType: connection.type, to: url)
            }
            finishSuccessfulExport()
        } catch {
            finishExport(throwing: error)
        }
    }

    private func beginExport(to url: URL) {
        exportStartedAt = .now
        exportedFileURL = url
        exportService = nil
        run.reset()
        let source = connection?.name ?? dataSourceRequest?.title ?? ""
        let stopper = run
        run.job = SheetJob(
            .dataExport,
            subject: url.lastPathComponent,
            connectionName: source,
            connectionIds: Set([connection?.id].compactMap { $0 }),
            scope: sheetWork
        ) { stopper.stop() }
        phase = .running
    }

    private func endRunningWork() {
        run.job?.end()
        run.job = nil
    }

    private func adopt(_ service: ExportService) {
        exportService = service
        run.service = service
        if run.isStopRequested {
            service.cancelExport()
        }
    }

    private func finishSuccessfulExport() {
        recordSuccessfulExport()
        let warnings = exportService?.state.warnings ?? []
        if hideSuccessDialog, warnings.isEmpty {
            isPresented = false
            return
        }
        phase = .finished(TransferResults.exportSucceeded(warnings: warnings, notes: exportService?.state.notes ?? []))
    }

    // A driver can report a stop as an error of its own, so a requested stop decides first.
    private func finishExport(throwing error: any Error) {
        let wasStopped = run.isStopRequested
            || error is PluginExportCancellationError
            || error is CancellationError
        guard !wasStopped else {
            phase = .form
            reportExportFinished(.cancelled)
            return
        }
        showExportError(error)
    }

    // Inside the lease, so every statement lands on the dialog's database, not where another tab parked the driver.
    @MainActor
    private func runTableExport(on driver: DatabaseDriver, databaseType: DatabaseType, to url: URL) async throws {
        let service = ExportService(driver: driver, databaseType: databaseType)
        adopt(service)
        try await service.export(objects: exportableObjects, config: config, to: url)
    }

    @MainActor
    private func runStreamingExport(
        on driver: DatabaseDriver,
        databaseType: DatabaseType,
        query: String,
        to url: URL
    ) async throws {
        let service = ExportService(driver: driver, databaseType: databaseType)
        adopt(service)
        try await service.exportStreamingQuery(query: query, config: config, to: url)
    }

    @MainActor
    private func startQueryResultsExport(to url: URL) async {
        if case .tables = mode { return }
        beginExport(to: url)
        defer { endRunningWork() }

        do {
            switch mode {
            case .streamingQuery(let connection, let query, _):
                guard let scope = exportScope else { throw ExportError.notConnected }
                let route = DatabaseManager.shared.executionRoute(for: scope)
                try await DatabaseManager.shared.withScopedDriver(
                    scope: scope,
                    route: route,
                    workload: .bulk,
                    cancellation: .untracked
                ) { driver in
                    try await runStreamingExport(on: driver, databaseType: connection.type, query: query, to: url)
                }
            case .queryResults(let connection, let tableRows, _, let fillUnloaded):
                let service = ExportService(
                    queryResultsDriver: DatabaseManager.shared.driver(for: connection.id),
                    databaseType: connection.type
                )
                adopt(service)
                try await service.exportQueryResults(
                    tableRows: tableRows, fillUnloaded: fillUnloaded, config: config, to: url
                )
            case .dataSource:
                guard let scope = selectedDataSourceScope else { throw ExportError.noTablesSelected }
                let service = ExportService()
                adopt(service)
                try await service.export(dataSource: scope.makeDataSource(), config: config, to: url)
            case .tables:
                throw ExportError.noTablesSelected
            }
            finishSuccessfulExport()
        } catch {
            finishExport(throwing: error)
        }
    }

    private func openContainingFolder() {
        guard let url = exportedFileURL else { return }
        NSWorkspace.shared.activateFileViewerSelecting([url])
    }
}

// MARK: - Preview

#Preview {
    let connection = DatabaseConnection(
        name: "Local MySQL",
        host: "localhost",
        database: "my_database",
        type: .mysql
    )

    return ExportDialog(
        isPresented: .constant(true),
        mode: .tables(connection: connection, preselection: .tables(names: ["users"], scope: nil))
    )
}

// One export at a time. Reference-typed so the running-work entry and the sheet stop the same run.
@MainActor
private final class ExportRun {
    var service: ExportService?
    var task: Task<Void, Never>?
    var job: SheetJob?
    private(set) var isStopRequested = false

    func reset() {
        service = nil
        isStopRequested = false
    }

    // Before a service exists the task is cancelled to end the lease wait. After, only the service
    // stops: a cancelled consumer can end a row stream normally and let a format save a cut file.
    func stop() {
        isStopRequested = true
        guard let service else {
            task?.cancel()
            return
        }
        service.cancelExport()
    }
}
