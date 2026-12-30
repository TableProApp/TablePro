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
    var onCopy: ((String) -> Void)?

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
    @State private var queryResultScopeId: String?
    @State private var resultFormHeight: CGFloat = 320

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
        dataSourceRequest?.scope(withId: dataSourceScopeId) ?? dataSourceRequest?.initialScope
    }

    private var queryResultRequest: QueryResultExportRequest? {
        guard case .queryResult(let request) = mode else { return nil }
        return request
    }

    private var selectedQueryResultScope: QueryResultExportScope? {
        queryResultRequest?.scope(withId: queryResultScopeId) ?? queryResultRequest?.initialScope
    }

    private var singleResultTitle: String? {
        dataSourceRequest?.title ?? queryResultRequest?.title
    }

    var dialogTitle: String {
        exportsSingleResult ? String(localized: "Export Results") : String(localized: "Export")
    }

    private var singleResultRowCount: Int? {
        switch mode {
        case .queryResult:
            return selectedQueryResultScope?.rowCount
        case .dataSource:
            return selectedDataSourceScope?.rowCount
        case .tables:
            return nil
        }
    }

    private static let clipboardFormatIds: Set<String> = ["csv", "json", "sql", "md", "mql"]

    static func copyUnavailableReason(formatId: String, fileExtension: String, isStreaming: Bool, rowCount: Int?) -> String? {
        guard clipboardFormatIds.contains(formatId), !fileExtension.contains(".") else {
            return String(localized: "Choose an uncompressed text format to copy results.")
        }
        guard !isStreaming, (rowCount ?? 0) > 0 else {
            return String(localized: "Only loaded rows can be copied.")
        }
        return nil
    }

    private var copyUnavailableReason: String? {
        Self.copyUnavailableReason(
            formatId: config.formatId, fileExtension: fileExtension,
            isStreaming: selectedQueryResultScope?.source.isStreaming ?? false, rowCount: singleResultRowCount
        )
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

    var body: some View {
        TransferScaffold(dialogTitle, lead: exportsSingleResult ? singleResultTitle : nil, stage: stage) {
            formContent
        } status: {
            if exportsSingleResult {
                resultCopyButton
            } else {
                profileMenu
            }
        } actions: {
            Button(String(localized: "Cancel")) { isPresented = false }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
                .disabled(isExporting)
            Button("Export…") {
                run.task = Task {
                    await performExport()
                }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(isExportDisabled)
        } running: {
            switch phase {
            case .installing(let install):
                PluginInstallProgressSheet(install: install)
            case .running:
                ExportProgressSheet(service: exportService ?? waitingService, fileName: config.fileName) {
                    run.stop()
                }
            case .form, .finished:
                EmptyView()
            }
        } finished: {
            if case .finished(let result) = phase {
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
            } else if let lastFormatId = TransferDialogStorage.shared.loadLastExportFormatId(forResults: exportsSingleResult),
                      available.contains(where: { type(of: $0).formatId == lastFormatId }) {
                config.formatId = lastFormatId
            } else if !available.contains(where: { type(of: $0).formatId == config.formatId }),
                      let first = available.first {
                config.formatId = type(of: first).formatId
            }
            captureSettingsSnapshot()
            dataSourceScopeId = dataSourceRequest?.initialScope?.id
            queryResultScopeId = queryResultRequest?.initialScope?.id
            config.tableName = queryResultRequest?.defaultSQLTableName ?? dataSourceRequest?.suggestedFileName ?? ""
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

    private var stage: TransferStage {
        switch phase {
        case .form: return .form
        case .installing, .running: return .running
        case .finished: return .finished
        }
    }

    @ViewBuilder
    private var formContent: some View {
        if exportsSingleResult {
            resultForm
        } else {
            let dialogWidth = leftPanelWidth + Self.optionsPanelWidth
            HStack(spacing: 0) {
                tableSelectionView
                    .frame(minWidth: leftPanelWidth, maxWidth: .infinity)
                Divider()
                exportOptionsView
                    .frame(width: Self.optionsPanelWidth)
            }
            .frame(minHeight: 320, idealHeight: 420, maxHeight: .infinity)
            .frame(minWidth: dialogWidth, idealWidth: dialogWidth, maxWidth: .infinity)
        }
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
                if exportedFileURL != nil {
                    Button("Show in Finder") {
                        openContainingFolder()
                        closeFromResult()
                    }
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

    // The options column is an inspector: it holds one control per option and gains nothing from
    // being wider. The tree beside it takes every point the user drags the sheet out to.
    private static let optionsPanelWidth: CGFloat = 280
    private static let singleResultWidth: CGFloat = 420

    private var leftPanelWidth: CGFloat {
        guard let plugin = currentPlugin else { return 240 }
        return type(of: plugin).perTableOptionColumns.isEmpty ? 240 : 380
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
                StatePane(.loading(.init(title: String(localized: "Loading databases…"))))
                    .frame(minHeight: 300, maxHeight: .infinity)
            } else if let loadFailure, databaseItems.isEmpty {
                StatePane(.failed(.init(
                    title: String(localized: "Couldn't Load Tables"),
                    message: loadFailure,
                    primary: PaneAction(String(localized: "Try Again")) { retryLoad() }
                )))
                .frame(minHeight: 300, maxHeight: .infinity)
            } else if databaseItems.isEmpty {
                StatePane(.empty(.init(
                    title: String(localized: "No Tables"),
                    message: String(localized: """
                        There is nothing here to export yet, or this user can't see it. Create a table, or check \
                        the user's privileges, then refresh.
                        """),
                    systemImage: "tray",
                    primary: PaneAction(String(localized: "Refresh")) { retryLoad() }
                )))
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

    // A profile can name objects of a kind a collapsed schema has not read yet, so those schemas
    // are read before it is matched against the tree.
    @MainActor
    private func applyProfile(_ profile: ExportProfile) async {
        profileApplication &+= 1
        let application = profileApplication
        let reconcile = availableFormatIds.contains(profile.formatId)
            ? selectFormat(profile.formatId)
            : formatReconciliation
        let formatId = config.formatId
        await reconcile?.value
        let named = Set(profile.entries.map { CatalogName($0.container) })
        for item in databaseItems where item.hasUnloadedObjects && named.contains(CatalogName(item.name)) {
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
                formatPickerSection
                VStack(spacing: 2) {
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
                .frame(maxWidth: .infinity, alignment: .center)
            }
            .padding(.horizontal, 16)
            .padding(.top, 16)
            .padding(.bottom, 12)

            Divider()

            ScrollView {
                formatOptions
                    .padding(.horizontal, 16)
                    .padding(.vertical, 12)
            }
            Spacer(minLength: 0)
        }
    }

    private var formatOptions: some View {
        VStack(alignment: .leading, spacing: 0) {
            if exportsSingleResult,
               config.formatId == "sql",
               selectedQueryResultScope?.source.supportsCustomSQLTableName ?? true {
                HStack(spacing: 8) {
                    Text("Table:")
                        .foregroundStyle(.secondary)
                    TextField(String(localized: "table_name"), text: $config.tableName)
                        .textFieldStyle(.roundedBorder)
                        .accessibilityIdentifier("export-sql-table-name")
                }
                .padding(.bottom, 12)
            }

            if let settable = currentPlugin as? any SettablePluginDiscoverable,
               let optionsView = settable.settingsView() {
                optionsView
                    .environment(\.exportListsDatabaseObjects, mode.listsDatabaseObjects)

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

    // The kinds the chosen format can write, narrowed to the kinds a driver can actually list. A
    // format that declares none of its own receives tables and views, which is what every format
    // written before object scope expects.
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
        case .queryResult:
            guard let scope = selectedQueryResultScope else { return true }
            return !scope.source.isStreaming && scope.rowCount == 0
        case .dataSource:
            return selectedDataSourceScope == nil || singleResultRowCount == 0
        case .tables:
            return exportableCount == 0
        }
    }

    // A format change changes which object kinds can be written. Kinds the new format cannot
    // write are dropped from the tree, and a format that reaches further than the last load did is
    // what makes a reload worth its round trips.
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

    // Intentionally leaves `settingsSnapshot` untouched so Cancel restores pre-dialog settings.
    private func resetCurrentFormatSettings() {
        guard let settable = currentPlugin as? any SettablePluginDiscoverable else { return }
        settable.resetSettingsToDefaults()
    }

    private var singleFileURL: URL? {
        exportService?.state.singleFileURL(for: exportedFileURL)
    }

    private func recordSuccessfulExport() {
        exportSucceeded = true
        TransferDialogStorage.shared.saveLastExportFormatId(config.formatId, forResults: exportsSingleResult)
        settingsSnapshot = nil
        reportExportFinished(.succeeded(OperationSummary(fileURL: singleFileURL)))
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

    // The sidebar lists exactly what the export scope already points at, so the rows carry
    // no qualifier. Naming the database here would reach the export data source as a schema
    // on the engines that group by schema, which is a different container.
    private func populateFromSidebarTables(of connection: DatabaseConnection) {
        guard !sidebarTables.isEmpty else { return }
        // These rows are the sidebar's, so they belong to the database being browsed. When the
        // dialog is scoped somewhere else they are the wrong tables under the right name, and a
        // failed load would leave them on screen looking like that database's contents.
        guard preselection.scopedDatabase == nil else { return }
        let dbName = connection.database
        // The preload builds only database containers, so a schema-scoped preselection would be read against the wrong one.
        guard preselection.everyScopeCovers(.database(dbName)) else { return }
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

    // A saved selection names its schemas on purpose, so the sidebar's schema filter must not make
    // it report its objects as gone.
    private func treeBuilder(for connection: DatabaseConnection) -> ExportTreeBuilder {
        let savedContainers = ExportProfileStorage.shared.profiles(for: connection.id)
            .flatMap { $0.entries.map(\.container) }
        let kept = SidebarSchemaFilter().keptSchemas(connectionId: connection.id, database: exportDatabaseName) ?? []
        return ExportTreeBuilder(
            connection: connection,
            exportDatabaseName: exportDatabaseName,
            preselection: preselection,
            supportedObjectKinds: supportedObjectKinds,
            schemaFilter: Set(kept.map { CatalogName($0) }),
            pinnedSchemas: Set((savedContainers + [exportScope?.schema].compactMap { $0 }).map { CatalogName($0) }),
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

    // A container the read found nothing in is dropped, the rule the tree is built with.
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

    private func copyResults() async {
        guard !isExportDisabled, copyUnavailableReason == nil else { return }
        let tempDirectory = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-export-\(UUID().uuidString)", isDirectory: true)
        let tempURL = tempDirectory.appendingPathComponent("export.\(fileExtension)")
        await startQueryResultsExport(to: tempURL, copiesToClipboard: true, cleanupDirectory: tempDirectory)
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
            await startQueryResultsExport(to: url, copiesToClipboard: false)
        } else {
            await startExport(to: url)
        }
    }

    // Counts pick between an explicit singular and plural key. Automatic grammar agreement is a
    // SwiftUI `Text` facility: `String(localized:)` returns `^[table](inflect: true)` verbatim.
    private func savePanelMessage(formatName: String) -> String {
        if let scope = selectedQueryResultScope, scope.source.isStreaming, scope.rowCount == nil || scope.isApproximateRowCount {
            return String(format: String(localized: "Export query results to %@"), formatName)
        }
        let knownCount = exportsSingleResult ? singleResultRowCount : exportableCount
        guard let count = knownCount else {
            let subject = singleResultTitle ?? config.fileName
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

    // The database this dialog exports from. Its connection carries the database the sheet
    // was opened against, and `resolvedScope` falls back to where the user is browsing when
    // that connection has no database of its own.
    private var exportScope: DatabaseScope? {
        guard let connection else { return nil }
        return DatabaseManager.shared.resolvedScope(database: connection.database, schema: nil, for: connection.id)
    }

    // The name of that database, for the container refs the preselection is matched against.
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

    private func beginExport(to url: URL?) {
        exportStartedAt = .now
        exportedFileURL = url
        exportService = nil
        run.reset()
        let source = connection?.name ?? singleResultTitle ?? ""
        let stopper = run
        run.job = SheetJob(
            .dataExport,
            subject: url?.lastPathComponent ?? config.fullFileName,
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

    private func finishSuccessfulExport(copiedToClipboard: Bool = false) {
        recordSuccessfulExport()
        let warnings = exportService?.state.warnings ?? []
        let result = TransferResults.exportSucceeded(
            rowCount: exportService?.state.processedRows,
            destinationName: singleFileURL?.lastPathComponent,
            copiedToClipboard: copiedToClipboard,
            warnings: warnings,
            notes: copiedToClipboard && warnings.isEmpty ? [] : (exportService?.state.notes ?? [])
        )
        if warnings.isEmpty && (copiedToClipboard || hideSuccessDialog) {
            isPresented = false
            if copiedToClipboard {
                onCopy?(result.message)
                AccessibilityAnnouncement.post(result.message)
            }
        } else {
            phase = .finished(result)
        }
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
        sourceTableName: String?,
        generatedColumns: Set<String>,
        to url: URL
    ) async throws {
        let service = ExportService(driver: driver, databaseType: databaseType)
        adopt(service)
        try await service.exportStreamingQuery(
            query: query,
            sourceTableName: sourceTableName,
            generatedColumns: generatedColumns,
            config: config,
            to: url
        )
    }

    @MainActor
    private func startQueryResultsExport(
        to url: URL,
        copiesToClipboard: Bool,
        cleanupDirectory: URL? = nil
    ) async {
        if case .tables = mode { return }
        beginExport(to: copiesToClipboard ? nil : url)
        defer {
            if let cleanupDirectory {
                try? FileManager.default.removeItem(at: cleanupDirectory)
            }
            endRunningWork()
        }

        do {
            if let cleanupDirectory {
                try FileManager.default.createDirectory(at: cleanupDirectory, withIntermediateDirectories: true)
            }
            try await PluginExportContext.$prefersUnicodeText.withValue(copiesToClipboard) {
                try await runQueryResultExport(to: url)
            }
            if copiesToClipboard {
                guard FileManager.default.fileExists(atPath: url.path) else {
                    throw ExportError.exportFailed(String(localized: "Split SQL exports can't be copied to the clipboard. Set Split every to One file, or save to a file instead."))
                }
                let data = try Data(contentsOf: url)
                let text = try Self.decodeClipboardText(from: data, fallbackEncoding: configuredTextEncoding())
                ClipboardService.shared.writeText(text)
            }
            finishSuccessfulExport(copiedToClipboard: copiesToClipboard)
        } catch {
            finishExport(throwing: error)
        }
    }

    @MainActor
    private func runQueryResultExport(to url: URL) async throws {
        switch mode {
        case .queryResult(let request):
            guard let selectedScope = selectedQueryResultScope else { throw ExportError.noTablesSelected }
            switch selectedScope.source {
            case .streamingQuery(let query, let sourceTableName, let generatedColumns):
                guard let scope = request.executionScope ?? exportScope else { throw ExportError.notConnected }
                let route = DatabaseManager.shared.executionRoute(for: scope)
                try await DatabaseManager.shared.withScopedDriver(
                    scope: scope, route: route, workload: .bulk, cancellation: .untracked
                ) { driver in
                    try await self.runStreamingExport(
                        on: driver, databaseType: request.connection.type,
                        query: query, sourceTableName: sourceTableName, generatedColumns: generatedColumns, to: url)
                }
            case .rows(let tableRows, let selectedRowIDs, let fillUnloaded):
                let service = ExportService(
                    queryResultsDriver: DatabaseManager.shared.driver(for: request.connection.id),
                    databaseType: request.connection.type)
                adopt(service)
                try await service.exportQueryResults(
                    tableRows: tableRows, fillUnloaded: fillUnloaded,
                    selectedRowIDs: selectedRowIDs, config: config, to: url)
            case .resultSets(let sets):
                let service = ExportService(
                    queryResultsDriver: DatabaseManager.shared.driver(for: request.connection.id),
                    databaseType: request.connection.type)
                adopt(service)
                try await service.exportQueryResultSets(sets, config: config, to: url)
            }
        case .dataSource:
            guard let scope = selectedDataSourceScope else { throw ExportError.noTablesSelected }
            let service = ExportService()
            adopt(service)
            try await service.export(dataSource: scope.makeDataSource(), config: config, to: url)
        case .tables:
            throw ExportError.noTablesSelected
        }
    }

    private func configuredTextEncoding() -> PluginTextEncoding {
        guard let settable = currentPlugin as? any SettablePluginDiscoverable,
              let data = settable.snapshotSettingsData(),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let raw = json["encoding"] as? String,
              let encoding = PluginTextEncoding(rawValue: raw) else {
            return .utf8
        }
        return encoding
    }

    internal static func decodeClipboardText(
        from data: Data,
        encoding: PluginTextEncoding = .utf8,
        fallbackEncoding: PluginTextEncoding? = nil
    ) throws -> String {
        let bom = PluginTextEncoding.utf8.byteOrderMark
        let payload = (encoding == .utf8 && data.starts(with: bom)) ? data.dropFirst(bom.count) : data[...]
        if let text = String(bytes: payload, encoding: encoding.stringEncoding) {
            return text.hasPrefix("\u{FEFF}") ? String(text.dropFirst()) : text
        }
        if let fallbackEncoding, fallbackEncoding != encoding,
           let text = String(bytes: data, encoding: fallbackEncoding.stringEncoding) {
            return text
        }
        throw ExportError.encodingFailed
    }

    private func openContainingFolder() {
        if let singleFileURL {
            NSWorkspace.shared.activateFileViewerSelecting([singleFileURL])
        } else if let exportedFileURL {
            NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: exportedFileURL.deletingLastPathComponent().path)
        }
    }
}

extension ExportDialog {
    @ViewBuilder
    private var resultCopyButton: some View {
        // A plugin can change the file extension in its own options, for example when gzip is toggled.
        if let plugin = currentPlugin as? any ObservableObject {
            observingCopyButton(plugin)
        } else {
            copyButton
        }
    }

    private func observingCopyButton(_ plugin: some ObservableObject) -> AnyView {
        AnyView(ObservedCopyButton(plugin: plugin) { copyButton })
    }

    private struct ObservedCopyButton<Plugin: ObservableObject, Content: View>: View {
        @ObservedObject var plugin: Plugin
        let content: () -> Content

        var body: some View { content() }
    }

    private var copyButton: some View {
        let reason = copyUnavailableReason
        return Button {
            run.task = Task { await copyResults() }
        } label: {
            Label("Copy", systemImage: "doc.on.doc")
        }
        .secondaryActionStyle()
        .disabled(isExportDisabled || reason != nil)
        .help(reason ?? String(localized: "Copy to Clipboard"))
        .accessibilityIdentifier("export-copy")
    }

    private var resultForm: some View {
        // Leave space for the sheet's title, buttons and the parent window's toolbar on short screens.
        let screenHeight = hostWindow?.screen?.visibleFrame.height ?? NSScreen.main?.visibleFrame.height ?? 768
        let heightLimit = min(540, max(240, screenHeight - 250))
        return ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Grid(alignment: .leading, horizontalSpacing: 10, verticalSpacing: 10) {
                    GridRow(alignment: .firstTextBaseline) {
                        Text("Rows:")
                            .gridColumnAlignment(.trailing)
                        if let request = queryResultRequest {
                            scopePicker(request.scopes, title: \.title, selection: $queryResultScopeId)
                        } else if let request = dataSourceRequest {
                            scopePicker(request.scopes, title: \.title, selection: $dataSourceScopeId)
                        }
                    }
                    GridRow(alignment: .firstTextBaseline) {
                        Text("Format:")
                        formatPicker
                            .labelsHidden()
                            .help(formatDescription)
                    }
                }

                if let notice = selectedQueryResultScope?.notice {
                    NoticeLabel(notice, severity: selectedQueryResultScope?.noticeSeverity ?? .warning)
                        .font(.subheadline)
                }
                Divider()
                formatOptions
                    .id(config.formatId)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .onGeometryChange(for: CGFloat.self) { $0.size.height.rounded(.up) } action: {
                resultFormHeight = $0
            }
        }
        .frame(width: Self.singleResultWidth, height: min(resultFormHeight, heightLimit))
    }

    @ViewBuilder
    private func scopePicker<Scope: Identifiable>(
        _ scopes: [Scope], title: KeyPath<Scope, String>, selection: Binding<String?>
    ) -> some View where Scope.ID == String {
        if scopes.count == 1, let only = scopes.first {
            Text(only[keyPath: title])
        } else {
            let picker = Picker("Rows", selection: selection) {
                ForEach(scopes) { scope in
                    Text(scope[keyPath: title]).tag(Optional(scope.id))
                }
            }
            .labelsHidden()
            .pickerStyle(.radioGroup)
            .accessibilityIdentifier("export-result-scope")

            if scopes.count == 2 {
                ViewThatFits(in: .horizontal) {
                    picker.horizontalRadioGroupLayout().fixedSize()
                    picker
                }
            } else {
                picker
            }
        }
    }

    private var formatDescription: String {
        currentPlugin.map { ExportFormatCatalog.description(for: $0) } ?? ""
    }

    private var formatPickerSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            formatPicker
            if !formatDescription.isEmpty {
                Text(formatDescription)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder
    private var formatPicker: some View {
        if availableFormats.isEmpty && formatsToOffer.isEmpty {
            HStack {
                Spacer()
                Text("No export formats available.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                Spacer()
            }
        } else {
            Picker(String(localized: "Format:"), selection: formatSelection) {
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
            .pickerStyle(.menu)
            .accessibilityIdentifier("export-format")
        }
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
