import SwiftUI
import TableProConnectionLibrary
import TableProDatabase
import TableProModels
import TableProPluginKit
import TableProSQLGrammar
import UniformTypeIdentifiers

struct TableListView: View {
    @Environment(AppState.self) private var appState
    @Environment(ConnectionCoordinator.self) private var coordinator
    @Environment(ScenePresenter.self) private var presenter

    private var connection: DatabaseConnection { coordinator.connection }
    private var tables: [TableInfo] { coordinator.tables }
    private var session: ConnectionSession? { coordinator.session }

    private var activeSchema: String? {
        coordinator.supportsSchemas ? coordinator.activeSchema : nil
    }

    /// Truncate and Drop write literal `TRUNCATE TABLE` / `DROP TABLE` below, so they are only
    /// offered where that is a statement the engine could run. On Redis the rows are keys and the
    /// driver tokenises the text as a Redis command, so `DROP TABLE "session:42"` came back as an
    /// unknown command after promising a delete.
    private var engineSpeaksSQLDDL: Bool {
        SQLDDLFallbackPolicy.allowsGeneratedDDL(databaseTypeId: connection.type.rawValue)
    }

    /// Scoped to the connection: one shared key leaves a filter from another connection applied
    /// to a list that never shows it.
    @SceneStorage private var storedSearch: String
    // What the field edits. Handed the scene's stored text, a focusable field made the list lay out without end.
    @State private var searchText = ""

    // Asks first where the switch ends an open transaction, as the title menu does.
    private let switchDatabase: (String) -> Void

    init(connectionId: UUID, switchDatabase: @escaping (String) -> Void) {
        self.switchDatabase = switchDatabase
        _storedSearch = SceneStorage(wrappedValue: "", "tableList.searchText.\(connectionId.uuidString)")
    }

    @State private var tableToTruncate: PendingTableAction?
    @State private var tableToDrop: PendingTableAction?
    @State private var failure: TableActionFailure?
    @State private var exportItem: MobileExportItem?
    @State private var showFilePicker = false
    @State private var filePickerTypes: [UTType] = []
    @State private var importFile: IdentifiableURL?

    private var canExport: Bool {
        session.map { ExportObjectListing.supportsExport($0.driver) } ?? false
    }

    private var canExportTable: Bool {
        session.map { ExportObjectListing.supportsTableExport($0.driver) } ?? false
    }

    // Read-Only hides what writes; Confirm Writes asks when the import starts.
    private var writesAllowed: Bool {
        !connection.safeModeLevel.blocksWrites && canExport
    }

    private var importFormats: [any ImportFormatPlugin] {
        guard writesAllowed else { return [] }
        let rows = MobileImportFormats.rowFormats(for: connection.type)
        return MobileImportFormats.offersSQLFile(for: connection.type) ? rows + [MobileImportFormats.sql] : rows
    }

    private var canRunSQLFile: Bool {
        writesAllowed && MobileImportFormats.offersSQLFile(for: connection.type)
    }

    private var exportDatabase: String? {
        coordinator.activeDatabase.isEmpty ? nil : coordinator.activeDatabase
    }

    private var exportSchema: String? {
        coordinator.supportsSchemas ? coordinator.activeSchema : nil
    }

    private var showTruncateConfirmation: Binding<Bool> {
        Binding(
            get: { tableToTruncate != nil },
            set: { if !$0 { tableToTruncate = nil } }
        )
    }

    private var showDropConfirmation: Binding<Bool> {
        Binding(
            get: { tableToDrop != nil },
            set: { if !$0 { tableToDrop = nil } }
        )
    }

    private var showFailure: Binding<Bool> {
        Binding(
            get: { failure != nil },
            set: { if !$0 { failure = nil } }
        )
    }

    // The same text as New Query from Table on the table's own screen.
    private func newQueryTemplate(for table: TableInfo) -> String? {
        QueryTemplate.selectAll(
            table: table.name, schema: coordinator.tableQualifier, type: connection.type,
            oracleRelease: SQLBuilder.oracleRelease(of: session?.driver)
        )
    }

    private var filteredTables: [TableInfo] {
        let filtered = searchText.isEmpty ? tables : tables.filter {
            $0.name.localizedCaseInsensitiveContains(searchText)
        }
        return filtered
    }

    /// Grouped by the kind's own answer rather than by two `==` filters, so a kind this list does
    /// not name cannot fall through both and disappear, which is what a MariaDB sequence did.
    private var tableSections: [(String, [TableInfo])] {
        let grouped = Dictionary(grouping: filteredTables, by: \.type.listSection)
        return TableInfo.TableKind.ListSection.allCases.compactMap { section in
            guard let items = grouped[section], !items.isEmpty else { return nil }
            return (sectionTitle(section), items)
        }
    }

    private func sectionTitle(_ section: TableInfo.TableKind.ListSection) -> String {
        switch section {
        case .tables: return coordinator.objectNoun.plural
        case .views: return String(localized: "Views")
        }
    }

    // A collapsed split view pushes the picked table; side by side it shows in the detail column at once.
    private var tableSelection: Binding<TableInfo?> {
        Binding(
            get: { coordinator.selectedTable },
            set: { table in
                coordinator.selectedTable = table
                if table != nil {
                    presenter.showDetail()
                }
            }
        )
    }

    var body: some View {
        List(selection: tableSelection) {
            ForEach(tableSections, id: \.0) { sectionTitle, items in
                Section {
                    // By bytes: `id` is the name, which merges two Redis keys spelled é two ways.
                    ForEach(items, id: \.nameBytes) { table in
                        TableRow(table: table, noun: coordinator.objectNoun)
                        .dimmedWhenDisabled()
                        .tag(table)
                        .contextMenu {
                            if let template = newQueryTemplate(for: table) {
                                Button {
                                    coordinator.openQueryEditor(with: template)
                                    presenter.showDetail()
                                } label: {
                                    Label("New Query from Table", systemImage: "square.and.pencil")
                                }
                                Divider()
                            }

                            Button {
                                ClipboardExporter.copyToClipboard(table.name)
                            } label: {
                                Label("Copy Name", systemImage: "doc.on.doc")
                            }

                            if canExportTable {
                                Button {
                                    presentExport(of: table)
                                } label: {
                                    Label("Export…", systemImage: "square.and.arrow.up")
                                }
                            }

                            let writesAllowed = !connection.safeModeLevel.blocksWrites && engineSpeaksSQLDDL
                            if writesAllowed && (table.type.allowsTruncate || table.type.allowsDrop) {
                                Divider()

                                if table.type.allowsTruncate {
                                    Button(role: .destructive) {
                                        tableToTruncate = PendingTableAction(table: table, placement: coordinator.tablePlacement)
                                    } label: {
                                        Label("Delete All Rows…", systemImage: "trash.slash")
                                    }
                                    .disabled(session == nil)
                                }

                                if table.type.allowsDrop {
                                    Button(role: .destructive) {
                                        tableToDrop = PendingTableAction(table: table, placement: coordinator.tablePlacement)
                                    } label: {
                                        Label("Drop Table…", systemImage: "trash")
                                    }
                                    .disabled(session == nil)
                                }
                            }
                        }
                        .hoverEffect()
                    }
                } header: {
                    HStack {
                        Text(sectionTitle)
                        Spacer()
                        Text("\(items.count)")
                            .font(.caption)
                            .foregroundStyle(Color.secondary)
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .toolbar { transferMenu }
        .sheet(item: $exportItem) { item in
            MobileExportSheet(
                input: item.input,
                environment: .live(connectionManager: appState.connectionManager, coordinator: coordinator)
            )
        }
        .fileImporter(isPresented: $showFilePicker, allowedContentTypes: filePickerTypes, allowsMultipleSelection: false) { result in
            guard case .success(let urls) = result, let url = urls.first else { return }
            importFile = IdentifiableURL(url: url)
        }
        .sheet(item: $importFile) { item in
            MobileImportSheet(fileURL: item.url) {
                Task { await coordinator.refreshTables() }
            }
            .environment(appState)
            .environment(coordinator)
        }
        .navigatorSearch(
            text: $searchText,
            prompt: Text(verbatim: coordinator.objectNoun.searchPrompt),
            isCovered: exportItem != nil || importFile != nil || showFilePicker
        )
        .textInputAutocapitalization(.never)
        .onAppear { searchText = storedSearch }
        .onChange(of: searchText) { storedSearch = searchText }
        .refreshable {
            await coordinator.refreshTables()
        }
        .onAppear {
            guard coordinator.pendingTableName != nil else { return }
            coordinator.navigateToPendingTable()
            if coordinator.pendingTableName == nil {
                presenter.showDetail()
            }
        }
        .overlay {
            if tables.isEmpty {
                emptyObjects
            } else if filteredTables.isEmpty && !searchText.isEmpty {
                ContentUnavailableView.search(text: searchText)
            }
        }
        .confirmationDialog(
            ConfirmationText.truncateTitle(tableToTruncate?.table.name ?? ""),
            isPresented: showTruncateConfirmation,
            titleVisibility: .visible
        ) {
            Button(String(localized: "Delete All Rows"), role: .destructive) {
                if let action = tableToTruncate {
                    Task {
                        let title = TableActionFailure.truncateTitle(action.table.name)
                        guard await provedOwner(orFailAs: title),
                              let driver = driver(for: action, orFailAs: title) else { return }
                        do {
                            let statement = SQLBuilder.truncateStatement(
                                table: action.table.name, schema: action.placement.schema,
                                database: action.placement.database, type: connection.type
                            )
                            _ = try await coordinator.track { try await driver.executeWrite([statement]) }
                            await coordinator.refreshTables()
                        } catch {
                            failure = TableActionFailure(title: title, message: error.localizedDescription)
                        }
                    }
                }
            }
        } message: {
            if let action = tableToTruncate {
                Text(ddlConfirmation(
                    String(
                        format: String(localized: "All data in \"%@\" will be permanently deleted."),
                        action.table.name
                    ),
                    at: action.placement
                ))
            }
        }
        .confirmationDialog(
            ConfirmationText.dropTitle(tableToDrop?.table.name ?? ""),
            isPresented: showDropConfirmation,
            titleVisibility: .visible
        ) {
            Button(String(localized: "Drop"), role: .destructive) {
                if let action = tableToDrop {
                    Task {
                        let title = TableActionFailure.dropTitle(action.table.name)
                        guard await provedOwner(orFailAs: title),
                              let driver = driver(for: action, orFailAs: title) else { return }
                        do {
                            let quoted = SQLBuilder.qualifiedIdentifier(
                                table: action.table.name, schema: action.placement.schema,
                                database: action.placement.database, for: connection.type
                            )
                            _ = try await coordinator.track { try await driver.executeWrite(["DROP TABLE \(quoted)"]) }
                            await coordinator.refreshTables()
                            coordinator.noteCatalogChanged(.tables, reloadedHere: true)
                        } catch {
                            failure = TableActionFailure(title: title, message: error.localizedDescription)
                        }
                    }
                }
            }
        } message: {
            if let action = tableToDrop {
                Text(ddlConfirmation(
                    String(
                        format: String(localized: "The table \"%@\" and all its data will be permanently deleted."),
                        action.table.name
                    ),
                    at: action.placement
                ))
            }
        }
        .onChange(of: coordinator.tablePlacement) {
            tableToTruncate = nil
            tableToDrop = nil
        }
        .alert(failure?.title ?? "", isPresented: showFailure, presenting: failure) { _ in
            Button("OK", role: .cancel) {}
        } message: { failure in
            Text(verbatim: failure.message)
        }
    }

    // The proof levels check it's you once the person confirmed, before the statement runs; the placement is checked after it.
    private func provedOwner(orFailAs title: String) async -> Bool {
        let outcome = await SafeModeProof().checkWrite { connection.safeModeLevel }
        if let error = outcome.error {
            failure = TableActionFailure(
                title: title,
                message: [error.message, error.recovery].compactMap { $0 }.joined(separator: " ")
            )
        }
        return outcome == .passed
    }

    private var emptyState: EmptyObjectsState {
        EmptyObjectsState(
            noun: coordinator.objectNoun,
            listsOneSchema: coordinator.supportsSchemas,
            listFailed: coordinator.tablesUnread,
            offers: EmptyObjectsState.Offers(
                otherDatabases: coordinator.offersOtherDatabases,
                otherSchemas: coordinator.offersOtherSchemas,
                runsSQLFile: canRunSQLFile,
                importsFiles: !importFormats.isEmpty
            )
        )
    }

    private var emptyObjects: some View {
        let state = emptyState
        return ContentUnavailableView {
            Label(state.title, systemImage: "tablecells")
        } description: {
            Text(verbatim: state.message)
        } actions: {
            ForEach(state.actions, id: \.self) { action in
                if action == state.actions.first {
                    emptyObjectsButton(action)
                        .mainActionButton()
                } else {
                    emptyObjectsButton(action)
                }
            }
        }
    }

    @ViewBuilder
    private func emptyObjectsButton(_ action: EmptyObjectsState.Action) -> some View {
        switch action {
        case .tryAgain:
            Button("Try Again") {
                Task { await coordinator.refreshTables() }
            }
        case .switchDatabase:
            Menu("Switch Database") {
                DatabasePicker(coordinator: coordinator, select: switchDatabase)
                    .pickerStyle(.inline)
                    .labelsHidden()
            }
            .menuStyle(.button)
        case .switchSchema:
            Menu("Switch Schema") {
                SchemaPicker(coordinator: coordinator)
                    .pickerStyle(.inline)
                    .labelsHidden()
            }
            .menuStyle(.button)
        case .runSQLFile:
            Button("Run SQL File…") { pickFile(for: [MobileImportFormats.sql]) }
        case .importFile:
            Button("Import…") { pickFile(for: importFormats) }
        }
    }

    @ToolbarContentBuilder
    private var transferMenu: some ToolbarContent {
        if canExport || !importFormats.isEmpty {
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    if canExport {
                        Button {
                            presentDatabaseExport()
                        } label: {
                            Label("Export Database…", systemImage: "square.and.arrow.up")
                        }
                    }
                    if !importFormats.isEmpty {
                        Button {
                            pickFile(for: importFormats)
                        } label: {
                            Label("Import…", systemImage: "square.and.arrow.down")
                        }
                    }
                    if canRunSQLFile {
                        Button {
                            pickFile(for: [MobileImportFormats.sql])
                        } label: {
                            Label("Run SQL File…", systemImage: "doc.text")
                        }
                    }
                } label: {
                    Label("More", systemImage: ToolbarSymbols.more())
                }
            }
        }
    }

    private func pickFile(for formats: [any ImportFormatPlugin]) {
        filePickerTypes = ImportPickerTypes.contentTypes(for: formats)
        showFilePicker = true
    }

    private func exportInput(title: String, fileName: String, scope: ExportScopeOption) -> MobileExportInput {
        MobileExportInput(
            title: title,
            fileName: fileName,
            connectionId: connection.id,
            databaseType: connection.type,
            database: exportDatabase,
            schema: exportSchema,
            safeModeLevel: connection.safeModeLevel,
            scopes: [scope]
        )
    }

    private func presentExport(of table: TableInfo) {
        exportItem = MobileExportItem(input: exportInput(
            title: String(localized: "Export Table"),
            fileName: table.name,
            scope: ExportScopeOption(kind: .wholeTable, source: .table(table.name))
        ))
    }

    // Named as the Mac names it: the container the objects sit in, else the database, else the connection.
    private func presentDatabaseExport() {
        let fileName = [exportSchema, exportDatabase, coordinator.displayName]
            .compactMap { $0 }
            .first { !$0.isEmpty } ?? String(localized: "Export")
        exportItem = MobileExportItem(input: exportInput(
            title: String(localized: "Export Database"),
            fileName: fileName,
            scope: ExportScopeOption(kind: .database, source: .database)
        ))
    }

    // Another window can switch the shared session between the tap and the confirmation; the table named in the dialog
    // may then sit in another database or schema, so nothing runs.
    private func driver(for action: PendingTableAction, orFailAs title: String) -> (any DatabaseDriver)? {
        guard action.placement == coordinator.tablePlacement, let driver = session?.driver else {
            failure = TableActionFailure(
                title: title,
                message: String(localized: "The connection moved to another database or schema. Choose the table again.")
            )
            return nil
        }
        return driver
    }

    private func ddlConfirmation(_ message: String, at placement: ConnectionCoordinator.TablePlacement) -> String {
        OpenTransactionWarning.ddlConfirmation(
            coordinator.location(database: placement.database, schema: placement.schema).confirming(message),
            type: connection.type,
            holdsTransaction: coordinator.transactionHold != nil
        )
    }
}

private struct PendingTableAction {
    let table: TableInfo
    let placement: ConnectionCoordinator.TablePlacement
}

nonisolated struct TableActionFailure: Equatable, Sendable {
    let title: String
    let message: String

    static func dropTitle(_ table: String) -> String {
        String(format: String(localized: "Couldn't Drop “%@”"), table)
    }

    static func truncateTitle(_ table: String) -> String {
        String(format: String(localized: "Couldn't Delete All Rows from “%@”"), table)
    }
}

private struct TableRow: View {
    let table: TableInfo
    let noun: DatabaseObjectNoun

    var body: some View {
        RowItemLabel(title: table.name) {
            Image(systemName: TableKindPresentation.systemImage(for: table.type))
                .foregroundStyle(.secondary)
                .frame(width: 24)
        } trailing: {
            if let rowCount = table.rowCount {
                MetadataBadge(CountText.compact(rowCount))
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(accessibilityLabel)
        .accessibilityHint(Text(verbatim: noun.openHint))
    }

    private var accessibilityLabel: Text {
        let kind = TableKindPresentation.accessibilityKind(for: table.type, noun: noun)
        if let rowCount = table.rowCount {
            return Text("\(kind), \(table.name), \(CountText.rows(rowCount))")
        }
        return Text("\(kind), \(table.name)")
    }
}
