import SwiftUI
import TableProFFI
import TableProImport
import TableProPluginKit
import TableProUtilities

// Saved queries with their folders, linked folders and Team Library queries. Starred objects live in Objects and
// favorite databases in the activity area's database menu.
internal struct QueriesNavigatorView: View {
    @ObservedObject private var teamLibrary = TeamLibrary.shared
    @ObservedObject private var teamConflicts = TeamLibrary.shared.conflicts
    @ObservedObject private var sidebarDisplay = SidebarDisplayPreferences.shared
    @ObservedObject private var gitStatusStore = LinkedFolderGitStatusStore.shared
    @ObservedObject private var gitActions = LinkedFolderGitActions.shared
    @Environment(\.sidebarRowSize) private var systemRowSize

    @StateObject private var viewModel: FavoritesSidebarViewModel
    @State private var folderToDelete: SQLFavoriteFolder?
    @State private var showDeleteFolderAlert = false
    @State private var linkedFileToTrash: LinkedSQLFavorite?
    @State private var showTrashLinkedFileAlert = false
    @State private var linkedMetadataTarget: LinkedSQLFavorite?
    @State private var linkedFolderToRemove: LinkedSQLFolder?
    @State private var showRemoveLinkedFolderAlert = false
    @State private var commitTarget: LinkedFolderCommitTarget?
    @State private var showsTeamLibraryConflicts = false
    @State private var moveToAnswer: QueryMoveEntry?
    @State private var teamQueryToEdit: TeamLibraryQuery?
    @State private var historyTarget: ItemHistoryTarget?
    let connectionId: UUID
    @ObservedObject private var sharedSidebarState: SharedSidebarState
    private var coordinator: MainContentCoordinator?

    // Trimmed once here, so the filters, the empty state and the database narrowing agree that a blank field is no search.
    private var searchText: String { sharedSidebarState.queriesSearchText.trimmingCharacters(in: .whitespaces) }
    private var activeDatabase: String? {
        let name = coordinator?.browseDatabaseName ?? ""
        return name.isEmpty ? nil : name
    }

    init(
        connectionId: UUID,
        sharedSidebarState: SharedSidebarState,
        coordinator: MainContentCoordinator?
    ) {
        self.connectionId = connectionId
        self.sharedSidebarState = sharedSidebarState
        _viewModel = StateObject(wrappedValue: FavoritesSidebarViewModel(connectionId: connectionId))
        self.coordinator = coordinator
    }

    var body: some View {
        VStack(spacing: 0) {
            TeamLibraryFailureNoticeBar()
            TeamLibraryWaitNoticeBar()
            QueryMoveNoticeBar { showMoveStatus($0) }
            TeamLibraryPublishNoticeBar()
            queriesContent
        }
    }

    @ViewBuilder
    private var queriesContent: some View {
        Group {
            let items = teamLibrary.moves.visible(viewModel.filteredNodes(searchText: searchText))
            let teamSections = teamLibrarySections
            switch FavoritesEmptyState.resolve(FavoritesEmptyState.Input(
                isInitialLoadComplete: viewModel.isInitialLoadComplete,
                hasAnyFavorite: !viewModel.nodes.isEmpty || !allTeamLibraryContent.isEmpty,
                hasVisibleContent: !items.isEmpty || teamSections.contains { !$0.nodes.isEmpty },
                searchText: searchText,
                isEnvironmentFiltered: false
            )) {
            case .loading:
                ProgressView()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            // Queries pass no environment filter and no starred tables, so the filter and table states never come back.
            case .noFavorites, .noFilterMatch, .favoriteTablesInOtherDatabases, .favoriteTablesMissing:
                emptyState
            case .noSearchMatch(let term):
                noSearchMatchState(term)
            case .content:
                favoritesList(items, teamSections: teamSections)
            }
        }
        .onAppear {
            viewModel.startWatchingLinkedFolders()
            coordinator?.queriesViewModel = viewModel
        }
        .sheet(item: $viewModel.editDialogItem) { item in
            FavoriteEditDialog(
                connectionId: connectionId,
                favorite: item.favorite,
                initialQuery: item.query,
                folderId: item.folderId,
                folders: viewModel.nodes.collectFolders()
            )
        }
        .messageAlert(Binding(
            get: { showDeleteFolderAlert ? folderToDelete.map(deleteFolderRequest) : nil },
            set: { if $0 == nil { showDeleteFolderAlert = false } }
        ))
        .sheet(item: $commitTarget) { target in
            LinkedFolderCommitSheet(target: target)
        }
        .sheet(isPresented: $showsTeamLibraryConflicts) {
            TeamLibraryFieldConflictSheet(model: teamConflicts)
        }
        .sheet(item: $moveToAnswer) { entry in
            QueryMoveAnswerSheet(entry: entry, databaseType: databaseType)
        }
        .sheet(item: $teamQueryToEdit) { query in
            TeamQueryEditSheet(
                query: query,
                folders: teamLibrary.content.folders.filter { $0.teamID == query.teamID },
                connectionId: connectionId
            )
        }
        .sheet(item: $historyTarget) { target in
            ItemHistorySheet(target: target)
        }
        .sheet(item: $linkedMetadataTarget) { file in
            LinkedFavoriteMetadataDialog(
                favorite: file,
                connectionId: connectionId,
                onSaved: {}
            )
        }
        .messageAlert(Binding(
            get: { showRemoveLinkedFolderAlert ? linkedFolderToRemove.map(removeLinkedFolderRequest) : nil },
            set: { if $0 == nil { showRemoveLinkedFolderAlert = false; linkedFolderToRemove = nil } }
        ))
        .messageAlert(Binding(
            get: { showTrashLinkedFileAlert ? linkedFileToTrash.map(trashLinkedFileRequest) : nil },
            set: { if $0 == nil { showTrashLinkedFileAlert = false; linkedFileToTrash = nil } }
        ))
        .messageAlert(Binding(
            get: { viewModel.showDeleteConfirmation ? deleteSavedQueriesRequest : nil },
            set: { request in
                guard request == nil, viewModel.showDeleteConfirmation else { return }
                viewModel.showDeleteConfirmation = false
            }
        ))
    }

    // Before the filter: the empty state asks whether the user owns anything, which the filtered list cannot answer.
    private var allTeamLibraryContent: [String] {
        teamLibrary.content.queries.map(\.rowID) + teamLibrary.content.folders.map(\.rowID)
    }

    private var teamLibrarySections: [TeamLibrarySection] {
        TeamLibraryTree.sections(TeamLibraryTree.Input(
            content: teamLibrary.content,
            moves: teamLibrary.moves,
            moveTeams: teamLibrary.moveTeams,
            editableTeamIDs: teamLibrary.editableTeamIDs,
            searchText: searchText,
            hasVaults: !teamLibrary.vaults.isEmpty,
            openVaultID: teamLibrary.content.connection(rowID: connectionId)?.teamID,
            teamName: { teamLibrary.teamName(of: $0) }
        ))
    }

    private var moveRules: QueryMoveRules {
        QueryMoveRules(moves: teamLibrary.moves, teams: teamLibrary.moveTeams)
    }

    private var databaseType: DatabaseType {
        DatabaseManager.shared.session(for: connectionId)?.connection.type ?? .postgresql
    }

    private func publishSavedQueriesToTeam(teamID: String) {
        TeamLibrarySavedQueriesPublishing.publish(to: teamID, through: teamLibrary) {
            showsTeamLibraryConflicts = true
        }
    }

    private func deleteTeamQuery(id: String) {
        guard let request = TeamLibraryDeletion.Request.query(rowID: id, in: teamLibrary) else { return }
        TeamLibraryDeletion.run(request, showConflicts: {
            showsTeamLibraryConflicts = true
        })
    }

    private func move(_ request: QueryMoveRequest, undoManager: UndoManager?, window: NSWindow?) {
        Task { @MainActor in
            await QueryMoveFlow.shared.move(
                await counting(request),
                shownConnectionID: connectionId,
                undoManager: undoManager,
                window: window
            )
        }
    }

    private func counting(_ request: QueryMoveRequest) async -> QueryMoveRequest {
        guard request.items.contains(where: \.isFolder) else { return request }
        guard let teamID = request.from.teamID else {
            return request.counting(
                folders: await SQLFavoriteManager.shared.fetchFolders().map {
                    QueryMoveRequest.Folder(
                        id: TeamLibraryID.of($0.id),
                        parentID: $0.parentId.map(TeamLibraryID.of),
                        connectionID: $0.connectionId.map(TeamLibraryID.of)
                    )
                },
                queries: await SQLFavoriteManager.shared.fetchFavorites().map {
                    QueryMoveRequest.Query(
                        folderID: $0.folderId.map(TeamLibraryID.of),
                        connectionID: $0.connectionId.map(TeamLibraryID.of)
                    )
                },
                shownConnectionID: TeamLibraryID.of(connectionId)
            )
        }
        return teamLibrary.content.counting(request, in: teamID)
    }

    private func showMoveStatus(_ entry: QueryMoveEntry) {
        if case .differs = entry.state, entry.hasSource {
            moveToAnswer = entry
            return
        }
        Task { await QueryMoveFlow.shared.showStatus(of: entry, window: coordinator?.contentWindow) }
    }

    private func copyTeamItems(teamID: String, items: [QueryItemKey]) {
        Task {
            await QueryMoveFlow.shared.copyToMyQueries(
                items,
                teamID: teamID,
                shownConnectionID: connectionId,
                window: coordinator?.contentWindow
            )
        }
    }

    private func favoritesList(_ items: [FavoriteNode], teamSections: [TeamLibrarySection]) -> some View {
        // The status is the whole library's, so the first team's header carries it.
        let statusHeaderId = teamSections.first.map { FavoritesOutlineNode.teamHeaderId($0.teamID) }
        let teamHeaders = Dictionary(
            teamSections.map { (FavoritesOutlineNode.teamHeaderId($0.teamID), $0.teamID) },
            uniquingKeysWith: { first, _ in first }
        )
        return FavoritesOutlineView(
            input: FavoritesOutlineInput(
                connectionId: connectionId,
                activeDatabase: activeDatabase,
                databaseGroups: [],
                databaseEntityName: "",
                databaseEntityNamePlural: "",
                isFiltering: !searchText.isEmpty,
                tables: [],
                queryNodes: items,
                teamSections: teamSections,
                renamingFolderId: viewModel.renamingFolderId,
                allFolders: viewModel.nodes.collectFolders(),
                teamLibraryTeams: teamLibrary.publishableTeams,
                hasTeamLibraryConflicts: !teamConflicts.conflicts.isEmpty,
                linkedFileGitStates: gitStatusStore.states(for: Self.linkedFavorites(in: items)),
                linkedFolderGitStates: linkedFolderGitStates,
                moveRules: moveRules,
                historyVaultIDs: teamLibrary.historyVaultIDs,
                showsEmptyQueries: searchText.isEmpty && !moveRules.teams.isEmpty
            ),
            selection: $sharedSidebarState.selectedFavorite,
            rowSizePreference: sidebarDisplay.options.rowSize,
            actions: FavoritesOutlineActions(
                primaryAction: { handlePrimaryAction($0) },
                deleteSelection: { deleteNode($0) },
                commitRename: { folder, name in viewModel.commitRenameFolder(folder, to: name) },
                cancelRename: { viewModel.cancelRenameFolder(id: $0) },
                performMenuCommand: { perform($0) },
                moveQueries: { move($0, undoManager: $1, window: $2) }
            ),
            row: { outlineRow($0, headerTeamID: teamHeaders[$0.id], showsStatus: $0.id == statusHeaderId) }
        )
    }

    // `NSHostingView` centers a narrower root view, so the row claims the full width or short content drifts.
    private func outlineRow(_ node: FavoritesOutlineNode, headerTeamID: String?, showsStatus: Bool) -> some View {
        rowContent(node, headerTeamID: headerTeamID, showsStatus: showsStatus)
            .font(resolvedRowSize.rowFont)
            .imageScale(.medium)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
    }

    // The cells host SwiftUI, so AppKit's row size never reaches the text unless it is passed in.
    private var resolvedRowSize: SidebarRowSize {
        SidebarRowSizeResolver.resolve(
            preference: sidebarDisplay.options.rowSize,
            system: systemRowSize
        )
    }

    // No `.contextMenu`: the outline owns the menu, so AppKit sets `clickedRow` and answers below the last row.
    @ViewBuilder
    private func rowContent(_ node: FavoritesOutlineNode, headerTeamID: String?, showsStatus: Bool) -> some View {
        switch node.kind {
        case .header(let title) where headerTeamID != nil:
            TeamLibraryHeader(
                title: title,
                font: .caption.weight(.semibold),
                scopeID: headerTeamID,
                showsStatus: showsStatus
            ) {
                showsTeamLibraryConflicts = true
            }
            // A group row's cell runs to the sidebar's edge, past where the rows under it end.
            .padding(.trailing)
        case .header(let title):
            Text(title)
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
                .accessibilityAddTraits(.isHeader)
        case .databaseEnvironment, .database, .table:
            EmptyView()
        case .query(let favoriteNode):
            QueryMoveMarked(mark: mark(of: favoriteNode)) { favoriteQueryRow(favoriteNode) }
        case .team(let teamNode):
            teamRow(teamNode)
        }
    }

    @ViewBuilder
    private func favoriteQueryRow(_ node: FavoriteNode) -> some View {
        switch node.content {
        case .favorite(let favorite):
            FavoriteRowView(favorite: favorite)
        case .folder(let folder):
            FavoriteFolderRowView(folder: folder)
        case .linkedFolder(let folder):
            LinkedFolderRowLabel(folder: folder, gitOperation: gitActions.operation(for: folder.id))
        case .linkedSubfolder(_, let displayName, _, _):
            LinkedSubfolderRowLabel(displayName: displayName)
        case .linkedFavorite(let linked):
            LinkedFavoriteRowView(favorite: linked, gitState: gitStatusStore.state(for: linked))
        }
    }

    private var linkedFolderGitStates: [UUID: LinkedFolderGitMenuState] {
        gitStatusStore.snapshots.mapValues { snapshot in
            LinkedFolderGitMenuState(
                hasChanges: !snapshot.statuses.isEmpty,
                isBusy: gitActions.operations[snapshot.repository.topLevel] != nil
            )
        }
    }

    private static func linkedFavorites(in nodes: [FavoriteNode]) -> [LinkedSQLFavorite] {
        nodes.flatMap { node in
            [node.asLinkedFavorite].compactMap { $0 } + linkedFavorites(in: node.children ?? [])
        }
    }

    // One line: the outline draws a uniform row, and a stacked caption would be clipped.
    private func teamRow(_ node: TeamLibraryNode) -> some View {
        Label {
            HStack(spacing: 6) {
                Text(node.name)
                    .lineLimit(1)
                if let detail = node.detail {
                    Text(detail)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
        } icon: {
            Image(systemName: node.isFolder ? "folder" : "books.vertical")
                .foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
    }

    private func mark(of node: FavoriteNode) -> QueryMoveMark? {
        switch node.content {
        case .favorite(let favorite):
            return teamLibrary.moves.mark(for: QueryItemKey(kind: .query, id: favorite.id.uuidString), in: .myQueries)
        case .folder(let folder):
            return teamLibrary.moves.mark(for: QueryItemKey(kind: .folder, id: folder.id.uuidString), in: .myQueries)
        case .linkedFavorite, .linkedFolder, .linkedSubfolder:
            return nil
        }
    }

    // Every open here is deliberate, so none may hand back a tab the next sidebar click throws away.
    private func handlePrimaryAction(_ kind: FavoritesOutlineNode.Kind) {
        switch kind {
        case .header, .databaseEnvironment, .database, .table:
            break
        case .query(let node):
            switch node.content {
            case .favorite(let favorite):
                coordinator?.insertFavorite(favorite)
            case .linkedFavorite(let linked):
                coordinator?.openLinkedFavorite(linked)
            case .folder, .linkedFolder, .linkedSubfolder:
                break
            }
        case .team(let node):
            if let query = node.query { openTeamQuery(id: query.rowID) }
        }
    }

    private func openTeamQuery(id: String) {
        guard let query = teamLibrary.content.query(rowID: id) else { return }
        coordinator?.openTeamQuery(query)
    }

    private func deleteNode(_ kind: FavoritesOutlineNode.Kind) {
        switch kind {
        case .header, .databaseEnvironment, .database, .table:
            break
        case .team(let node):
            if let query = node.query { deleteTeamQuery(id: query.rowID) }
        case .query(let node):
            switch node.content {
            case .favorite(let favorite):
                viewModel.deleteFavorite(favorite)
            case .linkedFavorite(let linked):
                linkedFileToTrash = linked
                showTrashLinkedFileAlert = true
            case .folder, .linkedFolder, .linkedSubfolder:
                break
            }
        }
    }

    // Confirmations set state this view owns, so the alert stays with the rest of the presentation.
    private func perform(_ command: FavoritesMenuCommand) {
        switch command {
        case .useDatabase, .setDatabaseEnvironment, .removeDatabaseFavorite, .openTable, .removeTableFavorite:
            break
        case .showERDiagram(let schema):
            coordinator?.showERDiagram(schema: schema)
        case .insertFavorite(let favorite):
            coordinator?.insertFavorite(favorite)
        case .runFavoriteInNewTab(let favorite):
            coordinator?.runFavoriteInNewTab(favorite)
        case .copyText(let text):
            ClipboardService.shared.writeText(text)
        case .editFavorite(let favorite):
            viewModel.editFavorite(favorite)
        case .moveFavorite(let id, let folderId):
            viewModel.moveFavorite(id: id, toFolder: folderId)
            if let folderId {
                FavoritesExpansionState.shared.setFolderExpanded(folderId, expanded: true, for: connectionId)
            }
        case .deleteFavorite(let favorite):
            viewModel.deleteFavorite(favorite)
        case .showFavoriteHistory(let favorite):
            coordinator?.showVersionHistory(of: favorite)
        case .shareFavorite(let favorite):
            coordinator?.shareFavorite(favorite)
        case .shareLinkedFavorite(let favorite):
            coordinator?.shareLinkedFavorite(favorite)
        case .openLinkedFavorite(let favorite):
            coordinator?.openLinkedFavorite(favorite)
        case .editLinkedMetadata(let favorite):
            linkedMetadataTarget = favorite
        case .copyLinkedFavoriteQuery(let favorite):
            guard let loaded = FileTextLoader.load(favorite.fileURL) else { return }
            ClipboardService.shared.writeText(loaded.content)
        case .revealLinkedFavorite(let favorite):
            coordinator?.revealLinkedFavoriteInFinder(favorite)
        case .trashLinkedFavorite(let favorite):
            linkedFileToTrash = favorite
            showTrashLinkedFileAlert = true
        case .showLinkedFileHistory(let favorite):
            coordinator?.showVersionHistory(of: favorite)
        case .discardLinkedFileChanges(let favorite):
            discardChanges(to: favorite)
        case .commitLinkedFile(let favorite):
            guard let folder = LinkedSQLFolderStorage.shared.loadFolders().first(where: { $0.id == favorite.folderId }) else {
                return
            }
            commitTarget = LinkedFolderCommitTarget(folder: folder, preselectedPath: favorite.relativePath)
        case .commitLinkedFolder(let folder):
            commitTarget = LinkedFolderCommitTarget(folder: folder)
        case .pullLinkedFolder(let folder):
            gitActions.pull(folder)
        case .pushLinkedFolder(let folder):
            gitActions.push(folder)
        case .copyPath(let path), .copyRelativePath(let path):
            ClipboardService.shared.writeText(path)
        case .revealLinkedSubfolder(let url):
            NSWorkspace.shared.activateFileViewerSelecting([url])
        case .revealLinkedFolder(let folder):
            viewModel.revealLinkedFolder(folder)
        case .setLinkedFolderEnabled(let folder, let isEnabled):
            viewModel.setLinkedFolder(folder, enabled: isEnabled)
        case .reloadLinkedFolders:
            viewModel.reloadLinkedFolders()
        case .addLinkedFolder:
            viewModel.chooseLinkedFolder()
        case .removeLinkedFolder(let folder):
            linkedFolderToRemove = folder
            showRemoveLinkedFolderAlert = true
        case .renameFolder(let folder):
            viewModel.startRenameFolder(folder)
        case .setFolderGlobal(let folder, let isGlobal):
            viewModel.setFolderGlobal(folder, isGlobal)
        case .newFavorite, .newFolder:
            viewModel.performCreation(command, coordinator: coordinator)
        case .deleteFolder(let folder):
            folderToDelete = folder
            showDeleteFolderAlert = true
        case .openTeamQuery(let id):
            openTeamQuery(id: id)
        case .editTeamQuery(let id):
            teamQueryToEdit = teamLibrary.content.query(rowID: id)
        case .deleteTeamQuery(let id):
            deleteTeamQuery(id: id)
        case .showTeamQueryHistory(let id):
            historyTarget = teamLibrary.content.query(rowID: id).map { query in
                teamLibrary.historyTarget(TeamLibraryItemRef(kind: .query, id: query.id), in: query.teamID, name: query.name)
            }
        case .copyTeamItems(let teamID, let items):
            copyTeamItems(teamID: teamID, items: items)
        case .deleteFavorites(let favorites):
            viewModel.deleteFavorites(favorites)
        // The outline sends a move with the undo manager and the window it belongs to.
        case .moveQueries:
            break
        case .showMoveStatus(let entry):
            showMoveStatus(entry)
        case .cancelMove(let entry):
            Task { await QueryMoveFlow.shared.cancel(entry, window: coordinator?.contentWindow) }
        case .newQuery:
            coordinator?.commandActions?.newTab()
        case .publishSavedQueriesToTeam(let teamID):
            publishSavedQueriesToTeam(teamID: teamID)
        case .resolveTeamLibraryConflicts:
            showsTeamLibraryConflicts = true
        }
    }

    private func discardChanges(to favorite: LinkedSQLFavorite) {
        let keepsStagedChanges = gitStatusStore.state(for: favorite)?.status?.hasStagedChanges == true
        Task { @MainActor in
            await coordinator?.discardChanges(to: favorite) {
                await AlertHelper.confirmLoss(
                    title: String(format: String(localized: "Discard Changes to “%@”?"), favorite.fileURL.lastPathComponent),
                    message: keepsStagedChanges
                        ? String(localized: "The file goes back to its staged version. You can't undo this action.")
                        : String(localized: "The file goes back to its last committed version. You can't undo this action."),
                    confirmButton: String(localized: "Discard Changes")
                )
            }
        }
    }

    // Stacked: on macOS 15 the default row of buttons is wider than the sidebar and got cut off.
    private var emptyState: some View {
        UnavailableStateView {
            Label(String(localized: "No Saved Queries"), systemImage: SidebarNavigator.queries.availableSymbolName)
        } description: {
            Text("Save a query from the editor to reuse it.")
        } actions: {
            VStack(spacing: 8) {
                Button(String(localized: "New Saved Query…")) {
                    viewModel.createFavorite()
                }
                Button(String(localized: "Link a Folder…")) {
                    viewModel.chooseLinkedFolder()
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func noSearchMatchState(_ term: String) -> some View {
        UnavailableStateView.search(text: term)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

// Each is a command the person chose from a menu, so the verb keeps Return (HIG Alerts, the Empty Trash rule).
fileprivate extension QueriesNavigatorView {
    func deleteFolderRequest(_ folder: SQLFavoriteFolder) -> MessageAlertRequest {
        .command(
            String(format: String(localized: "Delete the Folder “%@”?"), folder.name),
            message: String(localized: "The queries in it move up one level."),
            verb: String(localized: "Delete"),
            id: "delete-folder-\(folder.id)"
        ) { [viewModel] in
            viewModel.deleteFolder(folder)
        }
    }

    func removeLinkedFolderRequest(_ folder: LinkedSQLFolder) -> MessageAlertRequest {
        .command(
            String(format: String(localized: "Remove “%@” from the Sidebar?"), folder.name),
            message: String(localized: "The files on disk stay where they are."),
            verb: String(localized: "Remove"),
            id: "remove-linked-folder-\(folder.id)"
        ) { [viewModel] in
            viewModel.removeLinkedFolder(folder)
        }
    }

    func trashLinkedFileRequest(_ file: LinkedSQLFavorite) -> MessageAlertRequest {
        .command(
            String(format: String(localized: "Move “%@” to the Trash?"), file.name),
            message: String(localized: "You can put it back from the Trash."),
            verb: String(localized: "Move to Trash"),
            id: "trash-linked-file-\(file.id)"
        ) { [coordinator, viewModel] in
            if coordinator?.trashLinkedFavorite(file) == true {
                viewModel.reloadLinkedFolders()
            }
        }
    }

    var deleteSavedQueriesRequest: MessageAlertRequest {
        let favorites = viewModel.favoritesToDelete
        let title = favorites.count == 1
            ? String(format: String(localized: "Delete “%@”?"), favorites.first?.name ?? "")
            : String(format: String(localized: "Delete %lld Saved Queries?"), favorites.count)
        return .command(
            title,
            message: String(localized: "This can’t be undone."),
            verb: String(localized: "Delete"),
            id: "delete-saved-queries-" + favorites.map(\.id.uuidString).joined(separator: ",")
        ) { [viewModel] in
            viewModel.confirmDeleteFavorites()
        }
    }
}
