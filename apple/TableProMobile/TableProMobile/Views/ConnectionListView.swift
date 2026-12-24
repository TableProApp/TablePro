import CloudKit
import os
import SwiftUI
import TableProConnectionLibrary
import TableProImport
import TableProLogRedaction
import TableProModels
import TableProSyncTransport
import TipKit
import UniformTypeIdentifiers

nonisolated struct ConnectionTagToken: Identifiable, Hashable, Sendable {
    let id: UUID
    let name: String
}

struct ConnectionListView: View {
    private static let logger = Logger(subsystem: "com.TablePro", category: "ConnectionListView")

    @Environment(AppState.self) private var appState
    @Environment(AppLockState.self) private var lockState
    @Environment(ConnectionCoordinatorStore.self) private var coordinatorStore
    @Environment(ScenePresenter.self) private var presenter
    @Environment(SceneMenuState.self) private var menuState: SceneMenuState?
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.supportsMultipleWindows) private var supportsMultipleWindows
    @SceneStorage("lastConnectionId") private var selectedConnectionIdString: String?

    @State private var searchText = ""
    @State private var searchTokens: [ConnectionTagToken] = []
    @FocusState private var searchFocused: Bool
    @State private var matchesAllTags = false
    @State private var editMode: EditMode = .inactive
    @State private var selection: Set<LibraryRowID> = []
    @State private var renamingRow: LibraryRowID?
    @State private var connectionsPendingDeletion: Set<UUID> = []
    @State private var groupPendingDeletion: ConnectionGroup?
    @State private var isConfirmingSampleReset = false
    @State private var showingFileImporter = false
    // The connection the columns already present: a restore hold postpones only one they do not.
    @State private var shownConnectionId: UUID?
    // The first connection presented, restored or tapped, takes a collapsed split view to its column once.
    @State private var hasPlacedFirstConnection = false
    @State private var openRow: LibraryRowID?
    @State private var connectionAwaitingDiscard: UUID?
    @State private var connectionPendingDisconnect: UUID?
    @State private var importResult: MobileImportOutcomeMessage?
    @State private var scrollTarget: LibraryRowID?
    @State private var sampleFailure: SampleDatabaseFailure?
    @State private var duplicateFailure: LibraryWriteFailure?
    @State private var iCloudAccountAvailable = false
    @State private var tips = ConnectionListTips.makeGroup()

    private var selectedConnectionUUID: UUID? {
        selectedConnectionIdString.flatMap { UUID(uuidString: $0) }
    }

    private var presentedConnection: DatabaseConnection? {
        guard let id = selectedConnectionUUID,
              presenter.presentsConnection(isShown: shownConnectionId == id) else { return nil }
        return presentableRecord(for: id)
    }

    // A shown connection whose record turns Mac-only redials and ends on the refusal, so it is not closed here.
    private func presentableRecord(for id: UUID) -> DatabaseConnection? {
        guard let record = coordinatorStore.presentedRecord(for: id, in: appState.connections) else { return nil }
        return shownConnectionId == id || !MacOnlyConnection.isMacOnly(record) ? record : nil
    }

    // Outside edit mode the selection is the open connection, so the sidebar marks it the way Mail marks a mailbox.
    // A collapsed split view shows the library alone, where a kept mark would swallow a second tap on the same row.
    private var listSelection: Binding<Set<LibraryRowID>> {
        Binding(
            get: {
                if isEditing { return selection }
                guard horizontalSizeClass != .compact, let id = presentedConnection?.id else { return [] }
                if let openRow, case .connection(let rowConnectionId, _) = openRow, rowConnectionId == id {
                    return [openRow]
                }
                return [.connection(id, section: .connections)]
            },
            set: { rows in
                if isEditing {
                    selection = rows
                    return
                }
                guard let row = rows.first, case .connection(let id, _) = row else { return }
                requestOpen(id, from: row)
            }
        )
    }

    private var isSyncEnabled: Bool {
        appState.onboarding.isCloudSyncEnabled
    }

    private var isEditing: Bool {
        editMode == .active
    }

    // The title menu takes the room of one bar item on a phone. Edit and "+" are used more, so they stay on the bar.
    private var foldsSettingsIntoMore: Bool {
        !appState.projects.isEmpty
    }

    private var hasLibraryItems: Bool {
        !appState.connections.isEmpty || !appState.groups.isEmpty
    }

    private var listState: ConnectionListState {
        ConnectionListState.resolve(
            loadStatus: appState.loadStatus,
            hasLibraryItems: hasLibraryItems,
            hasActiveProject: appState.activeProject != nil,
            isSyncEnabled: isSyncEnabled,
            syncStatus: appState.syncCoordinator.status,
            hasCompletedFirstSync: appState.syncCoordinator.hasCompletedFirstSync
        )
    }

    private var query: LibraryQuery {
        LibraryQuery(
            text: searchText,
            tagIds: Set(searchTokens.map(\.id)),
            tagMatch: matchesAllTags ? .all : .any
        )
    }

    private var outlineRequest: LibraryOutlineRequest<DatabaseConnection, ConnectionGroup, ConnectionTag> {
        let scoped = appState.scopedLibrary
        return LibraryOutlineRequest(
            connections: scoped.connections,
            groups: scoped.groups,
            tags: appState.tags,
            sortMode: appState.libraryPreferences.sortMode,
            query: query,
            favoritesOrder: appState.libraryPreferences.favoritesOrder,
            lastConnected: appState.libraryPreferences.lastConnected
        )
    }

    private var outline: LibraryOutline {
        LibraryOutlineBuilder.build(outlineRequest)
    }

    private var suggestedTokens: [ConnectionTagToken] {
        let chosen = Set(searchTokens.map(\.id))
        let text = searchText.trimmingCharacters(in: .whitespaces)
        return appState.tags
            .filter { !chosen.contains($0.id) }
            .filter { text.isEmpty || $0.name.localizedCaseInsensitiveContains(text) }
            .map { ConnectionTagToken(id: $0.id, name: $0.name) }
    }

    private var selectedConnectionIds: [UUID] {
        ConnectionListSelection.connectionIds(in: selection, scopedTo: appState.scopedConnectionIds)
    }

    private var tipInputs: [Int] {
        [
            appState.onboarding.hasSeenOrigin && presenter.sheet == nil ? 1 : 0,
            appState.connections.count,
            appState.connections.contains(where: \.isFavorite) ? 1 : 0,
            appState.connections.contains { !$0.tagIds.isEmpty } ? 1 : 0
        ]
    }

    private var sceneObjects: SceneObjects {
        SceneObjects(appState: appState, coordinatorStore: coordinatorStore, presenter: presenter, menuState: menuState)
    }

    var body: some View {
        @Bindable var presenter = presenter
        NavigationSplitView(columnVisibility: $presenter.columnVisibility, preferredCompactColumn: $presenter.compactColumn) {
            content
                .modifier(ProjectTitleModifier(
                    activeProject: appState.activeProject,
                    projects: appState.orderedProjects,
                    selection: activeProjectBinding
                ))
                .toolbar { toolbarContent }
                .onChange(of: libraryMenuSignature, initial: true) { publishLibraryMenu() }
                .onChange(of: editMode) { _, mode in
                    guard mode == .inactive else {
                        presenter.noteUse(of: .sidebar)
                        return
                    }
                    selection = []
                }
                .onChange(of: searchFocused) { _, focused in
                    if focused { presenter.noteUse(of: .sidebar) }
                }
                .onChange(of: hasLibraryItems) { _, hasItems in
                    guard !hasItems else { return }
                    editMode = .inactive
                    selection = []
                }
                .onChange(of: appState.scopedConnectionIds) { _, scoped in
                    let kept = ConnectionListSelection.rows(selection, scopedTo: scoped)
                    guard kept != selection else { return }
                    selection = kept
                }
                .onChange(of: appState.tags) { _, tags in
                    let known = Set(tags.map(\.id))
                    searchTokens.removeAll { !known.contains($0.id) }
                }
                .onChange(of: searchTokens) { _, tokens in
                    guard !tokens.isEmpty else { return }
                    ConnectionListTips.tagFilterUsed()
                }
                .task(id: tipInputs) {
                    ConnectionListTips.libraryChanged(
                        isListReady: tipInputs[0] == 1,
                        connectionCount: tipInputs[1],
                        hasFavorites: tipInputs[2] == 1,
                        hasTaggedConnections: tipInputs[3] == 1
                    )
                }
                .task(id: isSyncEnabled) {
                    guard !isSyncEnabled else { return }
                    iCloudAccountAvailable = await appState.syncCoordinator.accountStatus() == .available
                }
                .task {
                    clearUnknownSelection()
                    presenter.beginLaunch(with: appState)
                    deliverPendingIntent()
                }
        } content: {
            if let connection = presentedConnection {
                ConnectedView(connection: connection, isCollapsed: horizontalSizeClass == .compact) {
                    disconnect(connection.id)
                }
                    .id(connection.id)
            } else {
                ContentUnavailableView {
                    Label("No Connection Selected", systemImage: "server.rack")
                } description: {
                    Text("Pick a connection to browse its objects.")
                } actions: {
                    // In portrait the split view opens with the library tucked away, whatever visibility it was given.
                    if presenter.columnVisibility != .all {
                        Button("Show Connections") { presenter.showLibrary() }
                            .mainActionButton()
                    }
                }
            }
        } detail: {
            ConnectionDetailColumn(connection: presentedConnection)
        }
        .openConnectionHost(presentedConnection, close: closeConnection)
        .onChange(of: presentedConnection?.id, initial: true) { _, id in
            presentedConnectionDidChange(to: id)
        }
        .sheet(item: $presenter.sheet, onDismiss: sheetDidDismiss) { sheet in
            sheetContent(sheet)
        }
        .fileImporter(
            isPresented: $showingFileImporter,
            allowedContentTypes: [.tableproConnectionShare],
            allowsMultipleSelection: false
        ) { result in
            guard case .success(let urls) = result, let url = urls.first else { return }
            presenter.present(.importFile(url))
        }
        .onChange(of: presenter.pendingIntent) { _, _ in
            deliverPendingIntent()
        }
        .onChange(of: presenter.holdsConnectionRestore) { _, _ in
            deliverPendingIntent()
        }
        .onChange(of: presenter.isHeldByEditor) { _, _ in
            deliverPendingIntent()
        }
        .onChange(of: lockState.isLocked) { _, locked in
            presenter.lockDidChange(locked)
            deliverPendingIntent()
        }
        .onChange(of: appState.loadStatus) { _, _ in
            clearUnknownSelection()
            deliverPendingIntent()
        }
        .onChange(of: appState.connections) { _, _ in
            clearUnknownSelection()
        }
        .alert(importResult?.title ?? "", isPresented: importResultPresented, presenting: importResult) { _ in
            Button(String(localized: "OK")) { importResult = nil }
        } message: { result in
            Text(result.message)
        }
        .sampleDatabaseFailureAlert($sampleFailure)
        .libraryWriteFailureAlert(duplicateFailure, onDismiss: { duplicateFailure = nil }, closeForm: {})
        .alert(refusal?.title ?? "", isPresented: refusalPresented, presenting: refusal) { _ in
            Button(String(localized: "OK")) { presenter.refusedConnectionId = nil }
        } message: { error in
            Text(verbatim: [error.message, error.recovery].compactMap { $0 }.joined(separator: " "))
        }
        .discardChangesDialog(isPresented: discardPresented) {
            guard let id = connectionAwaitingDiscard else { return }
            connectionAwaitingDiscard = nil
            open(id)
        }
        .confirmationDialog(
            disconnectionTitle,
            isPresented: disconnectPresented,
            titleVisibility: .visible,
            presenting: connectionPendingDisconnect
        ) { id in
            Button(String(localized: "Disconnect"), role: .destructive) { disconnect(id) }
        } message: { _ in
            Text("The open transaction is rolled back and its uncommitted changes are discarded.")
        }
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        switch listState {
        case .content(let syncProblem):
            libraryList(syncProblem: syncProblem)
        default:
            ConnectionListStatusView(state: listState, actions: emptyActions)
        }
    }

    private var emptyActions: ConnectionListEmptyActions {
        ConnectionListEmptyActions(
            start: perform,
            offersICloud: !isSyncEnabled && iCloudAccountAvailable,
            performSyncAction: { appState.performSyncAction($0) },
            retryLoad: { appState.retryLoadIfFailed() }
        )
    }

    private func libraryList(syncProblem: SyncError?) -> some View {
        let outline = outline
        let connectionsById = Dictionary(appState.connections.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let groupsById = Dictionary(appState.groups.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let canReorder = appState.libraryPreferences.sortMode == .manual && !outline.isQueryActive

        return List(selection: listSelection) {
            if let syncProblem {
                Section {
                    ConnectionListSyncProblemRow(error: syncProblem) { action in
                        appState.performSyncAction(action)
                    }
                }
            }
            if !outline.isQueryActive, !isEditing, let tip = tips.currentTip {
                Section {
                    TipView(tip)
                }
            }
            ForEach(outline.sections, id: \.kind) { section in
                Section {
                    switch section.kind {
                    case .favorites:
                        let favoriteIds = outline.connectionIds(in: .favorites)
                        ForEach(favoriteIds, id: \.self) { id in
                            connectionRow(connectionsById[id], section: .favorites)
                        }
                        .onMove(perform: canReorder ? reorderFavorites(favoriteIds) : nil)
                    case .recent:
                        ForEach(outline.connectionIds(in: .recent), id: \.self) { id in
                            connectionRow(connectionsById[id], section: .recent)
                        }
                    default:
                        ConnectionTreeLevel(
                            nodes: section.nodes,
                            canReorder: canReorder,
                            isExpanded: { groupExpansion($0, outline: outline) },
                            connectionRow: { connectionRow(connectionsById[$0], section: .connections) },
                            groupLabel: { groupRow(groupsById[$0], count: $1) },
                            reorderGroups: { appState.reorderGroups($0) },
                            reorderConnections: { appState.reorderConnections($0) }
                        )
                    }
                } header: {
                    sectionHeader(section.kind)
                }
            }
        }
        .listStyle(.insetGrouped)
        // A list with no rows drops the grouped background, and the empty states sit on it.
        .scrollContentBackground(.hidden)
        .background(Color(.systemGroupedBackground))
        .modifier(ScrollToRow(target: $scrollTarget))
        .overlay {
            if outline.isEmpty && outline.isQueryActive {
                if let project = appState.activeProject {
                    ContentUnavailableView {
                        Label(
                            String(format: String(localized: "No Results in %@"), project.name),
                            systemImage: "magnifyingglass"
                        )
                    } description: {
                        Text("Check the spelling or try a new search.")
                    } actions: {
                        Button("Search All Connections") {
                            appState.setActiveProject(nil)
                        }
                        .mainActionButton()
                    }
                } else {
                    ContentUnavailableView.search(text: searchText)
                }
            } else if let project = appState.activeProject, outline.isEmpty {
                ContentUnavailableView {
                    Label(
                        String(format: String(localized: "No Connections in %@"), project.name),
                        systemImage: "server.rack"
                    )
                } description: {
                    Text("Add a connection, or move one here from All Connections.")
                } actions: {
                    Button("New Connection…") {
                        presenter.present(.addConnection)
                    }
                    .mainActionButton()
                    .disabled(!appState.isLibraryWritable)
                }
            }
        }
        .environment(\.editMode, $editMode)
        .searchable(
            text: $searchText,
            tokens: $searchTokens,
            suggestedTokens: .constant(suggestedTokens),
            prompt: Text("Search Connections")
        ) { token in
            Label(token.name, systemImage: "tag")
        }
        .searchFocused($searchFocused)
        .modifier(SyncRefreshModifier(isEnabled: isSyncEnabled) {
            await appState.syncCoordinator.sync(.userRequest)
        })
        .confirmationDialog(deletionTitle, isPresented: deletionPresented, titleVisibility: .visible) {
            Button(String(localized: "Delete"), role: .destructive) {
                confirmConnectionDeletion()
            }
        } message: {
            Text(deletionMessage)
        }
        .confirmationDialog(
            ConfirmationText.deleteTitle(groupPendingDeletion?.name ?? ""),
            isPresented: groupDeletionPresented,
            titleVisibility: .visible
        ) {
            Button(String(localized: "Delete"), role: .destructive) {
                if let group = groupPendingDeletion {
                    appState.deleteGroup(group.id)
                }
            }
        } message: {
            if let group = groupPendingDeletion {
                Text(ConfirmationText.deleteGroupMessage(
                    deletesSubgroups: !LibraryGroupGraph(groups: appState.groups).descendantIds(of: group.id).isEmpty
                ))
            }
        }
        .confirmationDialog(
            String(localized: "Reset Sample Database?"),
            isPresented: $isConfirmingSampleReset,
            titleVisibility: .visible
        ) {
            Button(String(localized: "Reset"), role: .destructive) {
                resetSampleDatabase()
            }
        } message: {
            Text("Every change you made to the sample database is replaced with the original data.")
        }
    }

    @ViewBuilder
    private func sectionHeader(_ kind: LibrarySectionKind) -> some View {
        switch kind {
        case .favorites:
            Text("Favorites")
        case .recent:
            Text("Recent")
        default:
            Text("Connections")
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
                .dropDestination(for: String.self) { items, _ in
                    moveDropped(items, toGroup: nil)
                }
        }
    }

    // MARK: - Rows

    @ViewBuilder
    private func connectionRow(_ connection: DatabaseConnection?, section: LibrarySectionKind) -> some View {
        if let connection {
            let rowId = LibraryRowID.connection(connection.id, section: section)
            ConnectionListRow(
                model: ConnectionListRowModel(
                    connection: connection,
                    section: section,
                    tags: appState.tags,
                    groups: appState.groups,
                    holdsTransaction: appState.sessionTransactions.hold(for: connection.id) != nil,
                    status: coordinatorStore.existing(connection.id)?.displayStatus ?? .notConnected,
                    safeModeProof: .current
                ),
                isRenaming: renamingRow == rowId,
                onCommitRename: { commitRename(rowId, connectionId: connection.id, name: $0) },
                onCancelRename: { renamingRow = nil }
            )
            .id(rowId)
            .tag(rowId)
            .draggable(connection.id.uuidString)
            .swipeActions(edge: .leading) {
                favoriteButton(for: connection)
                    .tint(.yellow)
                if !connection.isSample {
                    Button {
                        presenter.present(.editConnection(connection))
                    } label: {
                        Label("Edit", systemImage: "slider.horizontal.3")
                    }
                    .tint(.blue)
                }
            }
            .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                trailingSwipeAction(for: connection, section: section)
            }
            .contextMenu {
                connectionMenu(for: connection, section: section)
            }
            .renameAction {
                ConnectionListTips.connectionMenuUsed()
                renamingRow = rowId
            }
        }
    }

    @ViewBuilder
    private func groupRow(_ group: ConnectionGroup?, count: Int) -> some View {
        if let group {
            ConnectionGroupRowLabel(group: group, connectionCount: count)
                .contentShape(Rectangle())
                .dropDestination(for: String.self) { items, _ in
                    moveDropped(items, toGroup: group.id)
                }
                .swipeActions(edge: .leading) {
                    Button {
                        presenter.present(.editGroup(group))
                    } label: {
                        Label("Edit", systemImage: "pencil")
                    }
                    .tint(.blue)
                }
                .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                    Button {
                        groupPendingDeletion = group
                    } label: {
                        Label("Delete", systemImage: "trash")
                    }
                    .tint(.red)
                }
                .contextMenu {
                    Button {
                        presenter.present(.editGroup(group))
                    } label: {
                        Label("Edit Group…", systemImage: "pencil")
                    }
                    if LibraryGroupGraph(groups: appState.groups).canCreateSubgroup(under: group.id) {
                        Button {
                            presenter.present(.newGroup(parentId: group.id))
                        } label: {
                            Label("New Subgroup…", systemImage: "folder.badge.plus")
                        }
                    }
                    if group.parentId == nil || appState.group(for: group.parentId) == nil {
                        moveToProjectMenu(connections: [], groups: [group.id])
                    }
                    Divider()
                    Button(role: .destructive) {
                        groupPendingDeletion = group
                    } label: {
                        Label("Delete Group…", systemImage: "trash")
                    }
                }
                .accessibilityAction(named: Text("Delete Group")) {
                    groupPendingDeletion = group
                }
        }
    }

    @ViewBuilder
    private func favoriteButton(for connection: DatabaseConnection) -> some View {
        Button {
            appState.setFavorite([connection.id], isFavorite: !connection.isFavorite)
            if !connection.isFavorite {
                ConnectionListTips.favoriteSet()
            }
        } label: {
            if connection.isFavorite {
                Label("Remove from Favorites", systemImage: "star.slash")
            } else {
                Label("Add to Favorites", systemImage: "star")
            }
        }
    }

    @ViewBuilder
    private func trailingSwipeAction(for connection: DatabaseConnection, section: LibrarySectionKind) -> some View {
        switch section {
        case .recent:
            Button {
                appState.libraryPreferences.removeFromRecent([connection.id])
            } label: {
                Label("Remove from Recent", systemImage: "clock.badge.xmark")
            }
            .tint(.gray)
        default:
            Button {
                connectionsPendingDeletion = [connection.id]
            } label: {
                Label("Delete", systemImage: "trash")
            }
            .tint(.red)
        }
    }

    @ViewBuilder
    private func connectionMenu(for connection: DatabaseConnection, section: LibrarySectionKind) -> some View {
        if !MacOnlyConnection.isMacOnly(connection) {
            Button {
                requestOpen(connection.id, from: .connection(connection.id, section: section))
            } label: {
                Label("Open", systemImage: "arrow.right.circle")
            }
            if supportsMultipleWindows {
                Button {
                    openInNewWindow(connection.id)
                } label: {
                    Label("Open in New Window", systemImage: "macwindow.badge.plus")
                }
            }
        }
        if offersDisconnect(connection.id) {
            Button {
                requestDisconnect(connection.id)
            } label: {
                Label("Disconnect", systemImage: "xmark.circle")
            }
            .disabled(holdsEditor(connection.id))
        }
        if !connection.isSample {
            Button {
                ConnectionListTips.connectionMenuUsed()
                presenter.present(.editConnection(connection))
            } label: {
                Label("Edit…", systemImage: "slider.horizontal.3")
            }
        }
        RenameButton()
        if !connection.isSample {
            Button {
                ConnectionListTips.connectionMenuUsed()
                duplicateFailure = LibraryWriteFailure(appState.duplicateConnection(connection.id), kind: .connection)
            } label: {
                Label("Duplicate", systemImage: "doc.on.doc")
            }
        }
        Divider()
        favoriteButton(for: connection)
        Button {
            ConnectionListTips.connectionMenuUsed()
            presenter.present(.moveConnections([connection.id]))
        } label: {
            Label("Move to Group…", systemImage: "folder")
        }
        // A connection in a group moves with its top-level group, which offers the same menu.
        if appState.group(for: connection.groupId) == nil {
            moveToProjectMenu(connections: [connection.id], groups: [])
        }
        if section == .recent {
            Button {
                appState.libraryPreferences.removeFromRecent([connection.id])
            } label: {
                Label("Remove from Recent", systemImage: "clock.badge.xmark")
            }
        }
        if connection.isSample {
            Button {
                isConfirmingSampleReset = true
            } label: {
                Label("Reset Database…", systemImage: "arrow.counterclockwise")
            }
        }
        Divider()
        Button(role: .destructive) {
            connectionsPendingDeletion = [connection.id]
        } label: {
            Label("Delete…", systemImage: "trash")
        }
    }

    // MARK: - Toolbar

    @ToolbarContentBuilder
    private var toolbarContent: some ToolbarContent {
        if !foldsSettingsIntoMore {
            ToolbarItem(placement: .topBarLeading) {
                settingsButton
            }
        }
        ToolbarItem(placement: .topBarTrailing) {
            moreMenu
        }
        if hasLibraryItems {
            ToolbarItem(placement: .topBarTrailing) {
                editButton
            }
            .keptOnBar()
        }
        ToolbarItem(placement: .topBarTrailing) {
            Button {
                presenter.present(.addConnection)
            } label: {
                Label("New Connection…", systemImage: "plus")
            }
            .keyboardShortcut("n", modifiers: .command)
            .disabled(!appState.isLibraryWritable)
        }
        .keptOnBar()
        if isEditing {
            ToolbarItemGroup(placement: .bottomBar) {
                let ids = selectedConnectionIds
                Button {
                    presenter.present(.moveConnections(ids))
                } label: {
                    Label("Move", systemImage: "folder")
                }
                .disabled(ids.isEmpty)
                let ungrouped = ungroupedConnectionIds(in: ids)
                if !appState.projects.isEmpty {
                    moveToProjectMenu(connections: ungrouped, groups: [])
                        .disabled(ungrouped.isEmpty)
                }
                selectionFavoriteButton(ids)
                Button(role: .destructive) {
                    connectionsPendingDeletion = Set(ids)
                } label: {
                    Label("Delete", systemImage: "trash")
                }
                .disabled(ids.isEmpty)
            }
        }
    }

    @ViewBuilder
    private func selectionFavoriteButton(_ ids: [UUID]) -> some View {
        let selected = Set(ids)
        let allFavorites = !ids.isEmpty && appState.connections.filter { selected.contains($0.id) }.allSatisfy(\.isFavorite)
        Button {
            appState.setFavorite(selected, isFavorite: !allFavorites)
        } label: {
            if allFavorites {
                Label("Unfavorite", systemImage: "star.slash")
            } else {
                Label("Favorite", systemImage: "star")
            }
        }
        .disabled(ids.isEmpty)
    }

    private func ungroupedConnectionIds(in ids: [UUID]) -> Set<UUID> {
        let selected = Set(ids)
        return Set(appState.connections
            .filter { selected.contains($0.id) && appState.group(for: $0.groupId) == nil }
            .map(\.id))
    }

    // Lists nothing until a project exists, so a library without projects keeps the menus it had.
    @ViewBuilder
    private func moveToProjectMenu(connections connectionIds: Set<UUID>, groups groupIds: Set<UUID>) -> some View {
        let projects = appState.orderedProjects
        if !projects.isEmpty {
            let scope = appState.projectScope
            let current = Set(
                appState.connections.filter { connectionIds.contains($0.id) }.map { scope.effectiveProjectId(of: $0) }
                    + appState.groups.filter { groupIds.contains($0.id) }.map { scope.effectiveProjectId(of: $0) }
            )
            Menu {
                Toggle("None", isOn: projectMembership(nil, current: current, connections: connectionIds, groups: groupIds))
                ForEach(projects) { project in
                    Toggle(isOn: projectMembership(project.id, current: current, connections: connectionIds, groups: groupIds)) {
                        Text(verbatim: project.name)
                    }
                }
            } label: {
                Label("Move to Project", systemImage: "square.stack")
            }
        }
    }

    private func projectMembership(
        _ projectId: UUID?,
        current: Set<UUID?>,
        connections connectionIds: Set<UUID>,
        groups groupIds: Set<UUID>
    ) -> Binding<Bool> {
        Binding(
            get: { current == [projectId] },
            set: { _ in
                ConnectionListTips.connectionMenuUsed()
                appState.moveToProject(projectId, connections: connectionIds, groups: groupIds)
            }
        )
    }

    private var activeProjectBinding: Binding<UUID?> {
        Binding(
            get: { appState.activeProjectId },
            set: { appState.setActiveProject($0) }
        )
    }

    private var settingsButton: some View {
        Button {
            presenter.present(.settings)
        } label: {
            Label("Settings…", systemImage: "gear")
        }
    }

    private var editButton: some View {
        Button {
            withMotion {
                editMode = isEditing ? .inactive : .active
            }
        } label: {
            if isEditing {
                Label("Done", systemImage: "checkmark")
            } else {
                Label("Edit", systemImage: "checklist")
            }
        }
    }

    private var moreMenu: some View {
        Menu {
            Picker(selection: sortModeBinding) {
                ForEach(LibrarySortMode.allCases, id: \.self) { mode in
                    Text(mode.mobileTitle).tag(mode)
                }
            } label: {
                Label("Sort By", systemImage: "arrow.up.arrow.down")
            }
            .pickerStyle(.menu)

            if searchTokens.count > 1 {
                Toggle("Match All Tags", isOn: $matchesAllTags)
            }

            Section {
                Button {
                    presenter.present(.newGroup(parentId: nil))
                } label: {
                    Label("New Group…", systemImage: "folder.badge.plus")
                }
                Button {
                    presenter.present(.tags)
                } label: {
                    Label("Manage Tags…", systemImage: "tag")
                }
                Button {
                    presenter.present(.projects)
                } label: {
                    Label("Manage Projects…", systemImage: "square.stack")
                }
            }
            .disabled(!appState.isLibraryWritable)

            Section {
                // The sample lands in no project, so a project's list would open it and never show it.
                if appState.activeProject == nil {
                    startMenuItem(.openSample)
                }
                startMenuItem(.importConnections)
                    .disabled(!appState.isLibraryWritable)
                Button {
                    presenter.presentSetupGuide()
                } label: {
                    Label("Welcome Tour", systemImage: "signpost.right")
                }
                .disabled(!appState.isLibraryWritable)
                Button {
                    presenter.present(.export)
                } label: {
                    Label("Export Connections…", systemImage: "square.and.arrow.up")
                }
                .disabled(!appState.scopedConnections.contains(where: \.participatesInSync))
            }

            if foldsSettingsIntoMore {
                Section {
                    settingsButton
                }
            }
        } label: {
            Label("More", systemImage: ToolbarSymbols.more())
        }
    }

    private func startMenuItem(_ action: LibraryStartAction) -> some View {
        Button {
            perform(action)
        } label: {
            Label {
                Text(action.title)
            } icon: {
                Image(systemName: action.systemImage)
            }
        }
    }

    // MARK: - Sheets

    @ViewBuilder
    private func sheetContent(_ sheet: SceneSheet) -> some View {
        switch sheet {
        case .firstRun(let pages):
            FirstRunSheet(pages: pages) { presenter.recordStartAction($0) }
                // Each question page has its own way out; a swipe would only bring the questions back next launch.
                .interactiveDismissDisabled(pages.contains { $0 != .origin })
        case .whatsNew(let version):
            WhatsNewSheet(version: version)
        case .addConnection:
            ConnectionFormSheet(connection: nil, objects: sceneObjects) { savedId in
                presenter.openAfterSheet(savedId)
                presenter.sheet = nil
            }
        case .editConnection(let connection):
            ConnectionFormSheet(connection: connection, objects: sceneObjects) { _ in
                presenter.sheet = nil
            }
        case .moveConnections(let ids):
            MoveToGroupSheet(connectionIds: ids)
        case .newGroup(let parentId):
            GroupFormSheet(parentId: parentId)
        case .editGroup(let group):
            GroupFormSheet(editing: group)
        case .tags:
            TagManagementView()
        case .projects:
            ProjectManagementView()
        case .settings:
            NavigationStack {
                SettingsView()
                    .toolbar {
                        ToolbarItem(placement: .topBarTrailing) {
                            CloseButton {
                                presenter.sheet = nil
                            }
                        }
                    }
            }
        case .importFile(let url):
            MobileConnectionImportSheet(fileURL: url) { outcome in
                if let message = presenter.finishImport(outcome, from: .fileOrLink) {
                    importResult = message
                }
            }
            .environment(appState)
        case .export:
            MobileConnectionExportSheet()
                .environment(appState)
        case .importData(let url):
            DataImportConnectionChooser(fileURL: url, objects: sceneObjects) { connectionId in
                presenter.requestDataImport(url, in: connectionId)
                presenter.sheet = nil
            }
            .environment(appState)
        case .connectionInfo(let connectionId):
            if let coordinator = coordinatorStore.existing(connectionId) {
                ConnectionInfoSheet(coordinator: coordinator, objects: sceneObjects)
            }
        }
    }

    // MARK: - Bindings

    private var sortModeBinding: Binding<LibrarySortMode> {
        Binding(
            get: { appState.libraryPreferences.sortMode },
            set: { appState.libraryPreferences.setSortMode($0) }
        )
    }

    private func groupExpansion(_ groupId: UUID, outline: LibraryOutline) -> Binding<Bool> {
        Binding(
            get: {
                outline.groupIdsExpandedByQuery.contains(groupId)
                    || appState.libraryPreferences.isGroupExpanded(groupId)
            },
            set: { appState.libraryPreferences.setGroup(groupId, expanded: $0) }
        )
    }

    private var deletionPresented: Binding<Bool> {
        Binding(
            get: { !connectionsPendingDeletion.isEmpty },
            set: { if !$0 { connectionsPendingDeletion = [] } }
        )
    }

    private var groupDeletionPresented: Binding<Bool> {
        Binding(
            get: { groupPendingDeletion != nil },
            set: { if !$0 { groupPendingDeletion = nil } }
        )
    }

    // Deleting a connection drops its session, and the server rolls back a transaction it held.
    private var deletionMessage: String {
        let holding = appState.connections.filter {
            connectionsPendingDeletion.contains($0.id) && appState.sessionTransactions.hold(for: $0.id) != nil
        }
        return OpenTransactionWarning.deletion(
            deletingCount: connectionsPendingDeletion.count,
            holdingTransactions: holding.map { $0.name.isEmpty ? $0.host : $0.name }
        )
    }

    private var deletionTitle: String {
        ConfirmationText.deleteConnectionsTitle(connectionsPendingDeletion.map(displayName(of:)))
    }

    private var disconnectionTitle: String {
        guard let connectionId = connectionPendingDisconnect else { return "" }
        return ConfirmationText.disconnectTitle(displayName(of: connectionId))
    }

    private func displayName(of connectionId: UUID) -> String {
        guard let connection = appState.connections.first(where: { $0.id == connectionId }) else { return "" }
        return connection.name.isEmpty ? connection.host : connection.name
    }

    private var importResultPresented: Binding<Bool> {
        Binding(
            get: { importResult != nil },
            set: { if !$0 { importResult = nil } }
        )
    }

    private var refusal: AppError? {
        guard let id = presenter.refusedConnectionId,
              let connection = appState.connections.first(where: { $0.id == id }),
              let error = IOSDriverFactory.refusal(for: connection) else { return nil }
        return ErrorClassifier.connectionFailure(error)
    }

    private var discardPresented: Binding<Bool> {
        Binding(
            get: { connectionAwaitingDiscard != nil },
            set: { if !$0 { connectionAwaitingDiscard = nil } }
        )
    }

    private var disconnectPresented: Binding<Bool> {
        Binding(
            get: { connectionPendingDisconnect != nil },
            set: { if !$0 { connectionPendingDisconnect = nil } }
        )
    }

    private var refusalPresented: Binding<Bool> {
        Binding(
            get: { refusal != nil },
            set: { if !$0 { presenter.refusedConnectionId = nil } }
        )
    }

    // MARK: - Actions

    // An unsaved edit on the open connection asks before another one replaces it; Back keeps it, as a switch did not.
    private func requestOpen(_ connectionId: UUID, from row: LibraryRowID) {
        openRow = row
        guard presenter.isHeldByEditor, selectedConnectionUUID != connectionId, !isMacOnly(connectionId) else {
            open(connectionId)
            return
        }
        connectionAwaitingDiscard = connectionId
    }

    private func open(_ connectionId: UUID) {
        guard !isMacOnly(connectionId) else {
            presenter.refusedConnectionId = connectionId
            return
        }
        ConnectionListTips.connectionOpened()
        hasPlacedFirstConnection = true
        selectedConnectionIdString = connectionId.uuidString
        presenter.showConnection()
    }

    private func closeConnection() {
        selectedConnectionIdString = nil
        presenter.showLibrary()
    }

    private func openInNewWindow(_ connectionId: UUID) {
        let activity = NSUserActivity(activityType: SceneIntent.viewConnectionActivity)
        activity.userInfo = ["connectionId": connectionId.uuidString]
        let request = UISceneSessionActivationRequest(role: .windowApplication, userActivity: activity, options: nil)
        UIApplication.shared.activateSceneSession(for: request) { error in
            Self.logger.error("Open in New Window failed: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
    }

    private func offersDisconnect(_ connectionId: UUID) -> Bool {
        guard let coordinator = coordinatorStore.existing(connectionId) else { return false }
        return ConnectionStatusPresentation(coordinator.displayStatus).offersDisconnect
    }

    private func holdsEditor(_ connectionId: UUID) -> Bool {
        let holdsHere = presenter.isHeldByEditor && selectedConnectionUUID == connectionId
        return holdsHere || coordinatorStore.existing(connectionId)?.anotherWindowHoldsEditor == true
    }

    // A held transaction is rolled back by the server when its session ends, so that asks first.
    private func requestDisconnect(_ connectionId: UUID) {
        guard coordinatorStore.existing(connectionId)?.transactionHold == nil else {
            connectionPendingDisconnect = connectionId
            return
        }
        disconnect(connectionId)
    }

    private func disconnect(_ connectionId: UUID) {
        if selectedConnectionUUID == connectionId {
            closeConnection()
        }
        coordinatorStore.disconnect(connectionId)
    }

    private func presentedConnectionDidChange(to id: UUID?) {
        shownConnectionId = id
        if id != nil, !hasPlacedFirstConnection {
            hasPlacedFirstConnection = true
            presenter.showConnection()
        }
        presenter.discardDataImport(unlessFor: selectedConnectionUUID)
        coordinatorStore.discardRemovedRecords()
    }

    private func isMacOnly(_ connectionId: UUID) -> Bool {
        guard let connection = appState.connections.first(where: { $0.id == connectionId }) else { return false }
        return MacOnlyConnection.isMacOnly(connection)
    }

    private func perform(_ action: LibraryStartAction) {
        switch action {
        case .turnOnICloud:
            guard !isSyncEnabled else { return }
            appState.setCloudSyncEnabled(true)
        case .importConnections:
            showingFileImporter = true
        case .addConnection:
            presenter.present(.addConnection)
        case .openSample:
            openSampleDatabase()
        }
    }

    private func reveal(_ connectionIds: [UUID]) {
        presenter.showLibrary()
        guard let plan = ConnectionListReveal.plan(
            revealing: connectionIds,
            in: outlineRequest,
            collapsedGroupIds: appState.libraryPreferences.collapsedGroupIds,
            isEditing: isEditing
        ) else { return }
        if plan.clearsQuery {
            searchText = ""
            searchTokens = []
        }
        for groupId in plan.groupIdsToExpand {
            appState.libraryPreferences.setGroup(groupId, expanded: true)
        }
        if let marked = plan.selection {
            selection = marked
        }
        scrollTarget = plan.scrollTarget
    }

    // MARK: - Menu Bar

    private var libraryMenuSignature: [Bool] {
        [appState.isLibraryWritable, appState.activeProject == nil, presenter.isHeldByEditor, showsLibraryList]
    }

    private var showsLibraryList: Bool {
        guard case .content = listState else { return false }
        return true
    }

    private func publishLibraryMenu() {
        menuState?.publishLibrary(LibraryMenuActions(
            canEditLibrary: appState.isLibraryWritable,
            // The sample lands in no project, so a project's list would open it and never show it.
            offersSample: appState.activeProject == nil,
            // A row with unsaved edits keeps the detail column, so no other connection opens over it.
            canOpenConnection: !presenter.isHeldByEditor,
            canFind: showsLibraryList,
            newConnection: { perform(.addConnection) },
            openSample: { perform(.openSample) },
            welcomeTour: { presenter.presentSetupGuide() },
            settings: { presenter.present(.settings) },
            find: {
                // A portrait iPad opens with the library tucked away.
                if presenter.columnVisibility != .all { presenter.showLibrary() }
                searchFocused = true
            }
        ))
    }

    private func openSampleDatabase() {
        do {
            let sampleId = try appState.openSampleDatabase()
            presenter.requestTable(SampleDatabaseInstaller.startingTable, in: sampleId)
            open(sampleId)
        } catch {
            sampleFailure = SampleDatabaseFailure(action: .open, message: error.localizedDescription)
        }
    }

    private func resetSampleDatabase() {
        Task {
            do {
                try await appState.resetSampleDatabase()
            } catch {
                sampleFailure = SampleDatabaseFailure(action: .reset, message: error.localizedDescription)
            }
        }
    }

    private func reorderFavorites(_ ids: [UUID]) -> (IndexSet, Int) -> Void {
        { source, destination in
            var ordered = ids
            ordered.move(fromOffsets: source, toOffset: destination)
            appState.reorderFavorites(ordered)
        }
    }

    private func moveDropped(_ items: [String], toGroup groupId: UUID?) -> Bool {
        let ids = items.compactMap(UUID.init(uuidString:))
        let known = Set(appState.connections.map(\.id))
        let moving = ids.filter(known.contains)
        guard !moving.isEmpty else { return false }
        appState.moveConnections(moving, toGroup: groupId)
        return true
    }

    private func commitRename(_ rowId: LibraryRowID, connectionId: UUID, name: String) {
        guard renamingRow == rowId else { return }
        renamingRow = nil
        appState.renameConnection(connectionId, to: name)
    }

    private func confirmConnectionDeletion() {
        let ids = connectionsPendingDeletion
        if let open = selectedConnectionUUID, ids.contains(open) {
            closeConnection()
        }
        selection = selection.filter { row in
            guard case .connection(let id, _) = row else { return true }
            return !ids.contains(id)
        }
        appState.removeConnections(ids)
        connectionsPendingDeletion = []
    }

    private func sheetDidDismiss() {
        let startAction = presenter.sheetDidDismiss(appState: appState)
        let handoff = presenter.takeHandoffAfterSheet()
        deliverPendingIntent()
        openConnectionForDataImport()
        switch handoff {
        case .open(let connectionId):
            // A new or imported connection opens over a row with unsaved edits only after the discard question.
            if presenter.isHeldByEditor, selectedConnectionUUID != connectionId, !isMacOnly(connectionId) {
                connectionAwaitingDiscard = connectionId
            } else {
                open(connectionId)
            }
        case .reveal(let connectionIds):
            reveal(connectionIds)
        case nil:
            break
        }
        if let startAction {
            perform(startAction)
        }
    }

    // The chooser has gone, so the chosen connection opens with no sheet over it.
    private func openConnectionForDataImport() {
        guard let pending = presenter.pendingDataImport, selectedConnectionUUID != pending.connectionId else { return }
        open(pending.connectionId)
    }

    private func deliverPendingIntent() {
        guard let intent = presenter.takeDeliverableIntent(
            isLocked: lockState.isLocked,
            isLibraryWritable: appState.isLibraryWritable
        ) else { return }
        switch intent {
        case .openConnection(let connectionId, let table):
            guard appState.connections.contains(where: { $0.id == connectionId }) else { return }
            if !isMacOnly(connectionId) {
                presenter.requestTable(table, in: connectionId)
            }
            open(connectionId)
        case .importConnections(let url):
            presenter.showLibrary()
            presenter.present(.importFile(url))
        case .importData(let url):
            // The connection on screen, or the one about to be restored, keeps its session and takes the file.
            if let connectionId = selectedConnectionUUID, presentableRecord(for: connectionId) != nil {
                presenter.requestDataImport(url, in: connectionId)
            } else {
                presenter.present(.importData(url))
            }
        }
    }

    private func clearUnknownSelection() {
        guard appState.loadStatus == .ready,
              let id = selectedConnectionUUID,
              presentableRecord(for: id) == nil else { return }
        closeConnection()
    }
}

private extension ToolbarContent {
    // A long project name pushes items into the system's overflow menu, and Done must not be the one that goes.
    @ToolbarContentBuilder
    func keptOnBar() -> some ToolbarContent {
        if #available(iOS 27.0, *) {
            visibilityPriority(.high)
        } else {
            self
        }
    }
}

// The title names the scope and its menu switches it. With no project the screen keeps its large "Connections" title
// and no menu: a title menu opens from an inline title.
private struct ProjectTitleModifier: ViewModifier {
    let activeProject: ConnectionProject?
    let projects: [ConnectionProject]
    let selection: Binding<UUID?>

    func body(content: Content) -> some View {
        if projects.isEmpty {
            content.navigationTitle("Connections")
        } else {
            content
                .navigationTitle(activeProject.map { Text(verbatim: $0.name) } ?? Text("All Connections"))
                .navigationBarTitleDisplayMode(.inline)
                .toolbarRole(.browser)
                .toolbarTitleMenu {
                    Picker("Project", selection: selection) {
                        Text("All Connections").tag(UUID?.none)
                        ForEach(projects) { project in
                            Text(verbatim: project.name).tag(Optional(project.id))
                        }
                    }
                    .pickerStyle(.inline)
                }
        }
    }
}

private struct ScrollToRow: ViewModifier {
    @Binding var target: LibraryRowID?

    // Driven by state rather than called from the reveal: rows of a group the same reveal opens exist only after that update.
    func body(content: Content) -> some View {
        ScrollViewReader { proxy in
            content.onChange(of: target, initial: true) { _, row in
                guard let row else { return }
                target = nil
                withMotion {
                    proxy.scrollTo(row, anchor: .top)
                }
            }
        }
    }
}

private struct SyncRefreshModifier: ViewModifier {
    let isEnabled: Bool
    let refresh: @Sendable () async -> Void

    func body(content: Content) -> some View {
        if isEnabled {
            content.refreshable(action: refresh)
        } else {
            content
        }
    }
}
