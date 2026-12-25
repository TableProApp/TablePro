//
//  ConnectionSwitcherPopover.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI
import TableProConnectionLibrary
import TableProPluginKit
import TableProUtilities

enum ConnectionSwitcherFilter {
    // A file connection's database is a whole path, which a short query matches letter by letter.
    private static let hostOrDatabaseWeight = 0.6

    // What the Welcome search reads beyond name, host and database. A tag or a group is found by its
    // own name, so each is a candidate of its own.
    struct Context {
        var tagNames: [UUID: String] = [:]
        var groupPaths: [UUID: [String]] = [:]

        static let empty = Context()

        init() {}

        init(tags: [ConnectionTag], groups: [ConnectionGroup]) {
            tagNames = Dictionary(tags.map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
            let graph = LibraryGroupGraph(groups: groups)
            groupPaths = Dictionary(
                groups.map { ($0.id, graph.pathNames(to: $0.id)) },
                uniquingKeysWith: { first, _ in first }
            )
        }

        func secondaryFields(of connection: DatabaseConnection) -> [String] {
            let path = connection.groupId.flatMap { groupPaths[$0] } ?? []
            return [connection.host, connection.database, connection.username, connection.libraryTypeName]
                + connection.tagIds.compactMap { tagNames[$0] }
                + path
                + (path.count > 1 ? [path.joined(separator: " ")] : [])
        }
    }

    static func matches(_ connection: DatabaseConnection, query: String, context: Context = .empty) -> Bool {
        let trimmed = query.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty else { return true }
        return FuzzyMatcher.matches(query: trimmed, candidate: connection.name)
            || context.secondaryFields(of: connection).contains { FuzzyMatcher.matches(query: trimmed, candidate: $0) }
    }

    static func score(_ connection: DatabaseConnection, query: String, context: Context = .empty) -> Double? {
        let trimmed = query.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty else { return nil }
        let nameScore = FuzzyMatcher.match(query: trimmed, candidate: connection.name).map { Double($0.score) }
        let otherScores = context.secondaryFields(of: connection).compactMap { candidate in
            FuzzyMatcher.match(query: trimmed, candidate: candidate).map { Double($0.score) * hostOrDatabaseWeight }
        }
        return ([nameScore].compactMap { $0 } + otherScores).max()
    }
}

enum ConnectionSwitcherSelection {
    static func moved(in ids: [UUID], from current: UUID?, by offset: Int) -> UUID? {
        guard !ids.isEmpty else { return nil }
        let currentIndex = current.flatMap { ids.firstIndex(of: $0) } ?? 0
        let newIndex = max(0, min(ids.count - 1, currentIndex + offset))
        return ids[newIndex]
    }

    // Never the row selected before the query: it can still match through its database path.
    static func preferred(
        in entries: [ConnectionSwitcherEntry],
        query: String,
        current: UUID?,
        context: ConnectionSwitcherFilter.Context = .empty
    ) -> UUID? {
        guard !query.trimmingCharacters(in: .whitespaces).isEmpty else {
            return entries.first { $0.id == current }?.id ?? entries.first?.id
        }
        var best: (id: UUID, score: Double)?
        for entry in entries {
            guard let score = ConnectionSwitcherFilter.score(entry.connection, query: query, context: context),
                  score > (best?.score ?? -.infinity) else { continue }
            best = (entry.id, score)
        }
        return best?.id ?? entries.first?.id
    }
}

/// The two sections list different things, a live session and a saved record, but the list shows one
/// kind of row, so they are resolved into one before they reach it.
struct ConnectionSwitcherEntry: Identifiable {
    let id: UUID
    let connection: DatabaseConnection
    let isActive: Bool
    var status: ConnectionDisplayStatus = .notConnected

    var presentation: ConnectionStatusPresentation {
        ConnectionStatusPresentation(status)
    }
}

/// The same list serves two commands: Switch Connection navigates, Move Tab to Connection picks
/// where one query tab goes.
internal enum ConnectionSwitcherPurpose {
    case switchConnection
    case moveTab(title: String, onPick: @MainActor (UUID) -> Void)
}

struct ConnectionSwitcherPopover: View {
    @ObservedObject private var databaseManager = DatabaseManager.shared
    @ObservedObject private var listPreferences = ConnectionListPreferences.shared
    /// An explicit closure rather than `@Environment(\.dismiss)`, because the presenter owns the
    /// surface: `dismiss` reaches a SwiftUI presentation, and this content is hosted in an AppKit
    /// popover or panel that SwiftUI knows nothing about. `PopoverPresenter` hands every caller the
    /// same shape.
    let dismiss: () -> Void

    /// The connection on screen, or for a move the one the tab is leaving, which the list leaves out.
    let currentConnectionId: UUID?

    let purpose: ConnectionSwitcherPurpose

    // Read when the view is made: the panel takes its size before the view appears, so a list loaded later would resize it.
    @State private var library = ConnectionSwitcherLibrary.current()
    @State private var selectedConnectionId: UUID?
    @State private var searchText = ""

    private var savedConnections: [DatabaseConnection] { library.savedConnections }
    private var groups: [ConnectionGroup] { library.groups }
    private var tags: [ConnectionTag] { library.tags }
    private var hostedWithoutSession: [DatabaseConnection] { library.hostedWithoutSession }
    private var statuses: [UUID: ConnectionDisplayStatus] { library.statuses }

    private var activeSessions: [UUID: ConnectionSession] {
        databaseManager.activeSessions
    }

    private var sortedSessions: [ConnectionSession] {
        Array(activeSessions.values).sorted { $0.lastActiveAt > $1.lastActiveAt }
    }

    /// Open means a window hosts it, which is not the same as a session existing for it. A
    /// workspace outlives its session, so a connect that failed, one the user cancelled and an
    /// explicit disconnect all leave a connection open with nothing in `activeSessions`.
    private var openEntries: [ConnectionSwitcherEntry] {
        var entries = sortedSessions.map {
            ConnectionSwitcherEntry(
                id: $0.id,
                connection: $0.connection,
                isActive: $0.id == currentConnectionId,
                status: statuses[$0.id] ?? .notConnected
            )
        }
        entries += hostedWithoutSession.map {
            ConnectionSwitcherEntry(
                id: $0.id,
                connection: $0,
                isActive: $0.id == currentConnectionId,
                status: statuses[$0.id] ?? .notConnected
            )
        }
        return entries
    }

    private var openConnectionIds: Set<UUID> {
        Set(activeSessions.keys).union(hostedWithoutSession.map(\.id))
    }

    private var inactiveSaved: [DatabaseConnection] {
        let open = openConnectionIds
        return savedConnections.filter { !open.contains($0.id) }
    }

    private var filteredOpen: [ConnectionSwitcherEntry] {
        let context = filterContext
        return openEntries.filter { ConnectionSwitcherFilter.matches($0.connection, query: searchText, context: context) }
    }

    private var filteredSaved: [DatabaseConnection] {
        let context = filterContext
        return inactiveSaved.filter { ConnectionSwitcherFilter.matches($0, query: searchText, context: context) }
    }

    private var filterContext: ConnectionSwitcherFilter.Context {
        ConnectionSwitcherFilter.Context(tags: tags, groups: groups)
    }

    private var orderedIds: [UUID] {
        sections.flatMap { $0.items.map(\.id) }
    }

    private var isFiltering: Bool {
        !searchText.trimmingCharacters(in: .whitespaces).isEmpty
    }

    private var movedTabTitle: String? {
        guard case .moveTab(let title, _) = purpose else { return nil }
        return title
    }

    private var excludedConnectionId: UUID? {
        guard case .moveTab = purpose else { return nil }
        return currentConnectionId
    }

    var body: some View {
        VStack(spacing: 0) {
            if let movedTabTitle {
                moveHeader(movedTabTitle)
            }

            searchField

            Divider()

            content

            if movedTabTitle == nil {
                Divider()

                manageButton
            }
        }
        .frame(width: ConnectionSwitcherSizing.width)
        .onAppear {
            if selectedConnectionId == nil {
                selectPreferred()
            }
        }
        /// The subject itself, not a `receive(on:)` wrapper: that builds a new publisher on every
        /// body pass, and every sender is already on the main actor.
        .onReceive(AppEvents.shared.connectionUpdated) { _ in
            reload()
            settleSelection()
        }
        .onReceive(AppEvents.shared.connectionWindowsChanged) { _ in
            reload()
            settleSelection()
        }
        .onReceive(AppEvents.shared.connectionStatusChanged) { _ in
            reload()
            settleSelection()
        }
        .onReceive(AppEvents.shared.connectionPhaseChanged) { _ in
            reload()
            settleSelection()
        }
        .onReceive(AppEvents.shared.connectionListStateChanged) { _ in
            reload()
            settleSelection()
        }
        .onReceive(ConnectionScope.shared.scopedSetChanged) { _ in
            reload()
            settleSelection()
        }
        .onChange(of: searchText) { _ in
            selectPreferred()
        }
    }

    private func moveHeader(_ title: String) -> some View {
        Text(String(format: String(localized: "Move “%@” to Connection"), title))
            .font(.headline)
            .lineLimit(1)
            .truncationMode(.middle)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 12)
            .padding(.top, 10)
            .padding(.bottom, 2)
            .accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("connection-switcher-move-header")
    }

    private var searchField: some View {
        NativeSearchField(
            text: $searchText,
            placeholder: String(localized: "Search"),
            onMoveUp: { moveSelection(by: -1) },
            onMoveDown: { moveSelection(by: 1) },
            onSubmit: { activateSelected() },
            focusOnAppear: true,
            accessibilityIdentifier: "connection-switcher-search"
        )
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
    }

    @ViewBuilder
    private var content: some View {
        let sections = self.sections
        if sections.allSatisfy({ $0.items.isEmpty }) {
            emptyState
                .frame(height: ConnectionSwitcherSizing.stateHeight)
        } else {
            list(sections)
                .frame(height: ConnectionSwitcherSizing.listHeight(for: sections))
        }
    }

    private var sections: [FieldDrivenListSection<ConnectionSwitcherEntry>] {
        ConnectionSwitcherSections.build(
            active: filteredOpen,
            library: LibraryOutlineRequest(
                connections: filteredSaved,
                groups: groups,
                tags: tags,
                sortMode: listPreferences.sortMode,
                favoritesOrder: listPreferences.favoritesOrder,
                lastConnected: RecentConnectionsStore.shared.lastConnected,
                includesRecent: listPreferences.showsRecent
            ),
            isFiltering: isFiltering,
            excluding: excludedConnectionId
        )
    }

    /// The search field keeps focus for the whole flow, so the list is a presentation of that
    /// field's selection rather than a second focusable control. See `FieldDrivenList`.
    private func list(_ sections: [FieldDrivenListSection<ConnectionSwitcherEntry>]) -> some View {
        FieldDrivenList(
            sections: sections,
            selection: Binding(
                get: { selectedConnectionId.map { [$0] } ?? [] },
                set: { selectedConnectionId = $0.first }
            ),
            accessibilityLabel: String(localized: "Connections"),
            rowHeight: ConnectionSwitcherSizing.rowHeight,
            onSingleClickAction: { activate(connectionId: $0) },
            onPrimaryAction: { activate(connectionId: $0) },
            row: { entry in
                connectionRow(entry)
            }
        )
        .frame(maxWidth: .infinity)
    }

    @ViewBuilder
    private var emptyState: some View {
        if searchText.isEmpty {
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Connections"),
                message: String(localized: "Connections you add in the Welcome window show here."),
                systemImage: "server.rack"
            )))
        } else {
            StatePane(.filteredEmpty(subject: searchText, clear: { searchText = "" }, edit: nil))
        }
    }

    // The library's own command, as a borderless button in the bar under the list rather than a row drawn to look like one.
    private var manageButton: some View {
        HStack {
            Button(String(localized: "Manage Connections")) {
                dismiss()
                WindowOpener.shared.openWelcome()
            }
            .buttonStyle(.borderless)
            .accessibilityIdentifier("connection-switcher-manage")
            Spacer()
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    private func connectionRow(_ entry: ConnectionSwitcherEntry) -> some View {
        let connection = entry.connection
        let group = connection.groupId.flatMap { id in groups.first { $0.id == id } }
        let connectionTags = connection.tagIds.compactMap { id in tags.first { $0.id == id } }
        return HStack(spacing: 8) {
            ConnectionTile(
                type: connection.type,
                iconName: connection.iconName,
                identityColor: connection.identityColor,
                size: 22
            )

            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 6) {
                    Text(connection.name)
                        .font(.body.weight(entry.isActive ? .semibold : .regular))
                        .lineLimit(1)
                    ConnectionEnvironmentLabel(
                        environment: ConnectionEnvironment.stored(in: connection.additionalFields),
                        safeMode: connection.safeModeLevel
                    )
                }

                HStack(spacing: 6) {
                    Text(connection.connectionSubtitle)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)

                    if let group {
                        ConnectionSymbolLabel(label: WelcomeRowPresentation.groupLabel(group))
                    }
                    if let tag = connectionTags.first {
                        ConnectionSymbolLabel(label: WelcomeRowPresentation.tagLabel(tag))
                    }
                }
            }

            Spacer()

            ConnectionStatusMark(presentation: entry.presentation)

            if entry.isActive {
                Image(systemName: "checkmark")
                    .font(.body.weight(.semibold))
                    .selectionAwareTint(.accentColor)
                    .accessibilityLabel(Text("Current connection"))
            }
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 2)
        .contentShape(Rectangle())
        .help(server(of: connection.id)?.text ?? connection.type.displayName)
    }

    private func server(of connectionId: UUID) -> ServerIdentityPresentation? {
        activeSessions[connectionId]?.driver?.serverIdentity.map(ServerIdentityPresentation.init)
    }

    // MARK: - Selection

    private func reload() {
        library = .current()
    }

    private func settleSelection() {
        let ids = orderedIds
        if let id = selectedConnectionId, ids.contains(id) { return }
        selectedConnectionId = ids.first
    }

    private func selectPreferred() {
        selectedConnectionId = ConnectionSwitcherSelection.preferred(
            in: sections.flatMap(\.items),
            query: searchText,
            current: currentConnectionId,
            context: filterContext
        )
    }

    private func moveSelection(by offset: Int) {
        if let next = ConnectionSwitcherSelection.moved(in: orderedIds, from: selectedConnectionId, by: offset) {
            selectedConnectionId = next
        }
    }

    private func activateSelected() {
        guard let id = selectedConnectionId else { return }
        activate(connectionId: id)
    }

    private func activate(connectionId: UUID) {
        switch purpose {
        case .switchConnection:
            switchTo(connectionId: connectionId)
        case .moveTab(_, let onPick):
            dismiss()
            onPick(connectionId)
        }
    }

    /// Command-click opens a saved connection in a window of its own, the modifier Finder and
    /// Safari use for the same intent. A connection already open is switched to either way: moving
    /// one between windows belongs to the connections strip, which owns that arrangement.
    private func switchTo(connectionId: UUID) {
        let opensNewWindow = NSApp.currentEvent?.modifierFlags.contains(.command) == true
        let name = sections.flatMap(\.items).first { $0.id == connectionId }?.connection.name
        dismiss()
        Task {
            do {
                if opensNewWindow {
                    try await TabRouter.shared.openConnectionPreferringNewWindow(id: connectionId)
                } else {
                    try await TabRouter.shared.route(.openConnection(connectionId))
                }
            } catch {
                guard !error.isUserCancellation else { return }
                await MainActor.run {
                    // A connect failure reports inline in the window's pane; only a failure to open one does here.
                    guard !WindowManager.shared.hasOpenWindow(for: connectionId) else { return }
                    AlertHelper.showError(
                        error,
                        title: ConnectionFailureClassifier.alertTitle(connectionName: name),
                        window: NSApp.keyWindow
                    )
                }
            }
        }
    }
}

// MARK: - Library

// What the switcher lists besides the live sessions, read from the stores and the open windows.
private struct ConnectionSwitcherLibrary {
    let savedConnections: [DatabaseConnection]
    let groups: [ConnectionGroup]
    let tags: [ConnectionTag]
    let hostedWithoutSession: [DatabaseConnection]
    let statuses: [UUID: ConnectionDisplayStatus]

    @MainActor
    static func current() -> ConnectionSwitcherLibrary {
        let saved = ConnectionStorage.shared.loadConnections()
        let groups = GroupStorage.shared.loadGroups()
        let hosted = WindowManager.shared.hostedWorkspaces()
        let sessionIds = Set(DatabaseManager.shared.activeSessions.keys)
        return ConnectionSwitcherLibrary(
            savedConnections: ConnectionSwitcherSections.listedSaved(saved, groups: groups, scope: .shared),
            groups: groups,
            tags: TagStorage.shared.loadTags(),
            hostedWithoutSession: ConnectionSwitcherSections.hostedWithoutSession(
                workspaces: hosted.map { ($0.connectionId, $0.connection) },
                sessionIds: sessionIds,
                saved: saved
            ),
            statuses: sessionIds.union(hosted.map(\.connectionId)).reduce(into: [:]) { result, id in
                result[id] = ConnectionStatusResolver.status(for: id)
            }
        )
    }
}

// MARK: - Sizing

// As tall as its rows, up to a cap where the list starts to scroll, like the database switcher (HIG Popovers).
internal enum ConnectionSwitcherSizing {
    static let width: CGFloat = 400
    static let rowHeight: CGFloat = 40
    static let stateHeight: CGFloat = 220
    // With the search field above and the button below, the whole chooser stays within 460 points.
    static let maximumListHeight: CGFloat = 380

    static func listHeight<Item: Identifiable>(for sections: [FieldDrivenListSection<Item>]) -> CGFloat {
        min(FieldDrivenListSizing.contentHeight(of: sections, rowHeight: rowHeight), maximumListHeight)
    }
}

// MARK: - Sections

internal enum ConnectionSwitcherSections {
    // The saved rows follow the active project. An open connection is listed from its session or its
    // window, never from here, so the one on screen stays in the list whatever project is active.
    @MainActor
    internal static func listedSaved(
        _ saved: [DatabaseConnection],
        groups: [ConnectionGroup],
        scope: ConnectionScope
    ) -> [DatabaseConnection] {
        scope.scoped(connections: saved, groups: groups).connections
    }

    /// `excluding` drops one connection before Recent is capped, so the cap counts only rows that
    /// can be shown.
    internal static func build(
        active: [ConnectionSwitcherEntry],
        library request: LibraryOutlineRequest<DatabaseConnection, ConnectionGroup, ConnectionTag>,
        isFiltering: Bool,
        excluding excludedId: UUID? = nil
    ) -> [FieldDrivenListSection<ConnectionSwitcherEntry>] {
        var library = request
        library.connections.removeAll { $0.id == excludedId }
        let byId = Dictionary(library.connections.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return build(
            active: active,
            saved: LibrarySorting.sorted(library.connections, mode: library.sortMode, lastConnected: library.lastConnected),
            groups: library.groups,
            isFiltering: isFiltering,
            favorites: LibraryOutlineBuilder.favoriteIds(library).compactMap { byId[$0] },
            recent: LibraryOutlineBuilder.recentIds(library).compactMap { byId[$0] },
            excluding: excludedId
        )
    }

    /// Open connections keep their own section at the top: they are the working set. Favorites and
    /// recent connections come next, then the library by group. Each connection is listed once, so
    /// a favorite is not repeated under its group here: the arrow keys walk every row, and a quick
    /// chooser with one connection in two places would stop twice on it.
    ///
    /// A filter collapses everything below the open connections back into one list. A search is a
    /// lookup rather than a browse, and a connection matching in each of eight groups would
    /// otherwise be eight one-row sections.
    internal static func build(
        active: [ConnectionSwitcherEntry],
        saved: [DatabaseConnection],
        groups: [ConnectionGroup],
        isFiltering: Bool,
        favorites: [DatabaseConnection] = [],
        recent: [DatabaseConnection] = [],
        excluding excludedId: UUID? = nil
    ) -> [FieldDrivenListSection<ConnectionSwitcherEntry>] {
        let listedActive = active.filter { $0.id != excludedId }
        let listedSaved = saved.filter { $0.id != excludedId }
        let listedFavorites = favorites.filter { $0.id != excludedId }
        let listedRecent = recent.filter { $0.id != excludedId }

        var sections = [
            FieldDrivenListSection(
                id: "active",
                title: String(localized: "Active Connections"),
                items: listedActive
            ),
        ]

        guard !isFiltering else {
            sections.append(
                FieldDrivenListSection(
                    id: "saved",
                    title: String(localized: "Saved Connections"),
                    items: listedSaved.map(entry)
                )
            )
            return sections
        }

        if !listedFavorites.isEmpty {
            sections.append(FieldDrivenListSection(
                id: "favorites",
                title: String(localized: "Favorites"),
                items: listedFavorites.map(entry)
            ))
        }
        if !listedRecent.isEmpty {
            sections.append(FieldDrivenListSection(
                id: "recent",
                title: String(localized: "Recent"),
                items: listedRecent.map(entry)
            ))
        }

        let listedIds = Set(listedFavorites.map(\.id)).union(listedRecent.map(\.id))
        let library = listedSaved.filter { !listedIds.contains($0.id) }
        let graph = LibraryGroupGraph(groups: groups)
        var byGroup: [UUID: [DatabaseConnection]] = [:]
        var ungrouped: [DatabaseConnection] = []
        for connection in library {
            if let groupId = connection.groupId, graph.contains(groupId) {
                byGroup[groupId, default: []].append(connection)
            } else {
                ungrouped.append(connection)
            }
        }

        let sectionsBeforeGroups = sections.count
        for flat in graph.flattened() {
            guard let connections = byGroup[flat.id], !connections.isEmpty else { continue }
            let names = graph.pathNames(to: flat.id)
            sections.append(
                FieldDrivenListSection(
                    id: "group-\(flat.id)",
                    title: names.joined(separator: " / "),
                    items: connections.map(entry)
                )
            )
        }

        guard !ungrouped.isEmpty else { return sections }

        /// "Ungrouped" only means anything beside a group. With no groups on screen there is
        /// nothing for it to contrast with, and the list is just the saved connections.
        let hasGroups = sections.count > sectionsBeforeGroups
        sections.append(
            FieldDrivenListSection(
                id: "ungrouped",
                title: hasGroups ? String(localized: "Ungrouped") : String(localized: "Saved Connections"),
                items: ungrouped.map(entry)
            )
        )
        return sections
    }

    /// The connections a window still holds with no session behind them, deduplicated and named.
    ///
    /// One connection can be hosted twice once it has been moved into a window of its own, and a
    /// workspace that never got as far as a session has no record of its own, so the saved list
    /// answers for it.
    internal static func hostedWithoutSession(
        workspaces: [(connectionId: UUID, connection: DatabaseConnection?)],
        sessionIds: Set<UUID>,
        saved: [DatabaseConnection]
    ) -> [DatabaseConnection] {
        var seen: Set<UUID> = []
        return workspaces.compactMap { workspace in
            guard !sessionIds.contains(workspace.connectionId),
                  seen.insert(workspace.connectionId).inserted else { return nil }
            return workspace.connection ?? saved.first { $0.id == workspace.connectionId }
        }
        .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    private static func entry(for connection: DatabaseConnection) -> ConnectionSwitcherEntry {
        ConnectionSwitcherEntry(id: connection.id, connection: connection, isActive: false)
    }
}
