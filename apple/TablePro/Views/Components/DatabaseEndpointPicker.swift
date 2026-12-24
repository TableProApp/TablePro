//
//  DatabaseEndpointPicker.swift
//  TablePro
//
//  Choosing the database an operation reads or writes.
//
//  This was an NSMenu whose submenus fetched on open, which cannot work:
//  AppKit runs a tracking session in `NSEventTrackingRunLoopMode`, the main
//  actor's executor is not drained in that mode, and a menu's `menuNeedsUpdate`
//  runs at most once per session. So the fetch never started while the menu was
//  up, and the "Loading…" row it left behind could never be replaced, however
//  many times the pointer went away and came back. A popover is the macOS idiom
//  for a toolbar control that reveals a chooser, and it runs an ordinary event
//  loop where `.task` and a spinner both behave.
//

import AppKit
import SwiftUI

internal enum DatabaseEndpointSide: Hashable {
    case source
    case target

    internal var title: String {
        switch self {
        case .source: return String(localized: "Source")
        case .target: return String(localized: "Target")
        }
    }

    /// What the toolbar button reads before anything is chosen. Neither side is preselected, so
    /// the write side of a comparison is always something the user named.
    internal var placeholderTitle: String {
        String(format: String(localized: "Choose %@"), title)
    }

    internal var caption: String {
        switch self {
        case .source: return String(localized: "Will not change")
        case .target: return String(localized: "Will be changed")
        }
    }

    internal var symbol: String {
        switch self {
        case .source: return "arrow.up.right.square"
        case .target: return "arrow.down.right.square"
        }
    }
}

// The search field keeps the focus and drives the list, as in the app's other choosers, so every level can be used
// from the keyboard. The levels are drawn here rather than in a NavigationStack, which shows no back button in a popover.
internal struct DatabaseEndpointPicker: View {
    internal let side: DatabaseEndpointSide
    internal let current: DatabaseEndpoint?
    internal let onPick: (DatabaseEndpoint) -> Void
    internal let dismiss: () -> Void

    internal static let contentSize = NSSize(width: 320, height: 400)

    @StateObject private var model = DatabaseEndpointPickerModel()
    @State private var path: [DatabaseEndpointRoute] = []
    @State private var connections: [DatabaseConnection] = []
    @State private var filter = ""
    @State private var highlighted: DatabaseEndpointPickerRow.ID?

    internal var body: some View {
        VStack(spacing: 0) {
            if let route = path.last {
                levelHeader(title(of: route))
            }
            level
        }
        .frame(width: Self.contentSize.width, height: Self.contentSize.height)
        .onAppear { connections = ConnectionScope.shared.connections }
        // A sync pull or a switch from the menu bar can change the list under an open popover.
        .onReceive(ConnectionScope.shared.scopedSetChanged) { _ in
            connections = ConnectionScope.shared.connections
            let kept = DatabaseEndpointRoute.path(path, listing: Set(connections.map(\.id)))
            if kept != path {
                show(kept)
            }
        }
        .task(id: path) { await loadLevel() }
    }

    // MARK: - Levels

    /// Each level filters its own list, so moving between them starts clean rather than arriving at a database list
    /// already narrowed by a connection's name.
    private func show(_ newPath: [DatabaseEndpointRoute], highlighting row: DatabaseEndpointPickerRow.ID? = nil) {
        path = newPath
        filter = ""
        highlighted = row
    }

    // Back lands on the row that opened the level just left.
    private func goBack() {
        show(Array(path.dropLast()), highlighting: path.last?.rowID)
    }

    private func connection(_ id: UUID) -> DatabaseConnection? {
        connections.first { $0.id == id }
    }

    private func title(of route: DatabaseEndpointRoute) -> String {
        switch route {
        case let .databases(connectionId):
            return connection(connectionId)?.name ?? ""
        case let .schemas(endpoint, _):
            return endpoint.databaseLabel
        }
    }

    private func levelHeader(_ title: String) -> some View {
        HStack(spacing: 6) {
            Button {
                goBack()
            } label: {
                Label(String(localized: "Back"), systemImage: "chevron.backward")
                    .labelStyle(.iconOnly)
                    .frame(width: 20, height: 20)
                    .contentShape(.rect)
            }
            .buttonStyle(.borderless)
            .keyboardShortcut("[", modifiers: .command)
            .help(String(localized: "Back"))
            .accessibilityIdentifier("database-endpoint-back")
            Text(title)
                .font(.headline)
                .lineLimit(1)
                .truncationMode(.middle)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
        .padding(.top, 8)
    }

    @ViewBuilder
    private var level: some View {
        switch path.last {
        case .none:
            connectionLevel
        case let .databases(connectionId):
            if let connection = connection(connectionId) {
                databaseLevel(connection)
            }
        case let .schemas(endpoint, connectionId):
            if let connection = connection(connectionId) {
                schemaLevel(endpoint, connection: connection)
            }
        }
    }

    private func loadLevel() async {
        switch path.last {
        case .none:
            return
        case let .databases(connectionId):
            guard let connection = connection(connectionId) else { return }
            await model.loadDatabases(for: connection)
        case let .schemas(endpoint, connectionId):
            guard let connection = connection(connectionId) else { return }
            await model.loadSchemas(for: endpoint, connection: connection)
        }
    }

    @ViewBuilder
    private var connectionLevel: some View {
        if connections.isEmpty {
            UnavailableStateView {
                Label("No Saved Connections", systemImage: "externaldrive.badge.questionmark")
            } description: {
                Text("Add a connection first.")
            }
        } else {
            searchableList(
                DatabaseEndpointPickerRow.connections(connections, side: side),
                prompt: String(localized: "Search Connections"),
                label: String(localized: "Connections")
            )
        }
    }

    @ViewBuilder
    private func databaseLevel(_ connection: DatabaseConnection) -> some View {
        switch model.databases(for: connection.id) {
        case .loading:
            loadingPane
        case let .failed(message):
            failurePane(message, fallback: knownDatabase(of: connection)) {
                await model.loadDatabases(for: connection, reload: true)
            }
        case let .loaded(names):
            searchableList(
                DatabaseEndpointPickerRow.databases(
                    names,
                    of: connection,
                    opensSchemas: PluginManager.shared.supportsSchemaSwitching(for: connection.type)
                ),
                prompt: String(localized: "Search Databases"),
                label: String(localized: "Databases")
            )
        }
    }

    /// There is deliberately no "All schemas". Comparing every schema at once reads two schemas'
    /// same-named tables as one object, and the generated ALTER carries no schema of its own, so it
    /// would land on whichever schema the connection happens to be on.
    @ViewBuilder
    private func schemaLevel(_ endpoint: DatabaseEndpoint, connection: DatabaseConnection) -> some View {
        switch model.schemas(for: endpoint) {
        case .loading:
            loadingPane
        case let .failed(message):
            failurePane(message) { await model.loadSchemas(for: endpoint, connection: connection, reload: true) }
        case let .loaded(names):
            if names.isEmpty {
                UnavailableStateView {
                    Label("No Schemas", systemImage: "tray")
                } description: {
                    Text("This database reports no schemas.")
                }
            } else {
                searchableList(
                    DatabaseEndpointPickerRow.schemas(names, of: endpoint),
                    prompt: String(localized: "Search Schemas"),
                    label: String(localized: "Schemas")
                )
            }
        }
    }

    // MARK: - Search and list

    /// A server answers with hundreds of databases and the picker is 320 points wide, so scrolling
    /// is not a way to find one. `NSSearchField` rather than a text field: it brings the clear
    /// button and it takes Escape itself, so clearing a filter never closes the popover.
    private func searchableList(_ rows: [DatabaseEndpointPickerRow], prompt: String, label: String) -> some View {
        let matching = DatabaseEndpointPickerRow.matching(rows, query: filter)
        let selected = DatabaseEndpointPickerRow.highlight(
            highlighted, in: matching, current: filter.isEmpty ? current : nil
        )
        return VStack(spacing: 0) {
            NativeSearchField(
                text: Binding(get: { filter }, set: { text in
                    guard text != filter else { return }
                    filter = text
                    highlighted = nil
                }),
                placeholder: prompt,
                controlSize: .small,
                onMoveUp: { highlighted = DatabaseEndpointPickerRow.moved(from: selected, by: -1, in: matching) },
                onMoveDown: { highlighted = DatabaseEndpointPickerRow.moved(from: selected, by: 1, in: matching) },
                onSubmit: { activate(selected, in: matching) },
                focusOnAppear: true,
                accessibilityIdentifier: "database-endpoint-search"
            )
            // A field of its own for each level, so each one takes the focus as it appears.
            .id(path)
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            Divider()
            if matching.isEmpty {
                noMatchesPane
            } else {
                FieldDrivenList(
                    sections: [FieldDrivenListSection(id: "rows", items: matching)],
                    selection: Binding(
                        get: { selected.map { [$0] } ?? [] },
                        set: { highlighted = $0.first }
                    ),
                    accessibilityLabel: label,
                    onSingleClickAction: { activate($0, in: matching) },
                    onPrimaryAction: { activate($0, in: matching) },
                    accessibilityIdentifier: "database-endpoint-list",
                    row: { rowView($0) }
                )
            }
        }
    }

    private func activate(_ id: DatabaseEndpointPickerRow.ID?, in rows: [DatabaseEndpointPickerRow]) {
        guard let row = rows.first(where: { $0.id == id }), row.isEnabled else { return }
        switch row.choice {
        case let .open(route):
            show(path + [route])
        case let .pick(endpoint):
            onPick(endpoint)
            dismiss()
        }
    }

    private func rowView(_ row: DatabaseEndpointPickerRow) -> some View {
        HStack(spacing: 6) {
            if let connection = row.connection {
                swatch(connection)
                    .opacity(row.isEnabled ? 1 : 0.5)
            }
            Text(row.title)
                .lineLimit(1)
                .truncationMode(.middle)
                .foregroundStyle(row.isEnabled ? .primary : .secondary)
                .layoutPriority(1)
            Spacer(minLength: 8)
            if let reason = row.reason {
                Text(String(localized: "Read-Only"))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .accessibilityLabel(reason)
            }
            if row.isPick(of: current) {
                Image(systemName: "checkmark")
                    .foregroundStyle(.secondary)
                    .accessibilityLabel(String(localized: "Selected"))
            }
            if case .open = row.choice, row.isEnabled {
                Image(systemName: "chevron.forward")
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
        }
        .help(row.help)
    }

    private var noMatchesPane: some View {
        UnavailableStateView {
            Label("No Matches", systemImage: "magnifyingglass")
        } description: {
            Text("Nothing here matches the search.")
        }
    }

    // MARK: - States

    private var loadingPane: some View {
        VStack(spacing: 8) {
            ProgressView()
                .controlSize(.small)
            Text("Connecting…")
                .font(.callout)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // A user who may not list the server's databases can still reach the one the open connection names.
    private func knownDatabase(of connection: DatabaseConnection) -> DatabaseEndpoint? {
        let base = DatabaseEndpoint.from(connection: connection)
        guard !base.database.isEmpty, DatabaseManager.shared.driver(for: connection.id) != nil else { return nil }
        return base
    }

    private func choose(_ endpoint: DatabaseEndpoint) {
        guard PluginManager.shared.supportsSchemaSwitching(for: endpoint.databaseType) else {
            onPick(endpoint)
            dismiss()
            return
        }
        show(path + [.schemas(endpoint, endpoint.connectionId)])
    }

    private func failurePane(
        _ message: String,
        fallback: DatabaseEndpoint? = nil,
        retry: @escaping () async -> Void
    ) -> some View {
        UnavailableStateView {
            Label("Couldn't Read This Connection", systemImage: "exclamationmark.triangle")
        } description: {
            RevealedTextView(message)
        } actions: {
            Button("Try Again") {
                Task { await retry() }
            }
            if let fallback {
                Button(String(format: String(localized: "Use Only \u{201C}%@\u{201D}"), fallback.databaseLabel)) {
                    choose(fallback)
                }
            }
        }
    }

    private func swatch(_ connection: DatabaseConnection) -> some View {
        ConnectionTile(
            type: connection.type,
            iconName: connection.iconName,
            identityColor: connection.identityColor,
            size: 16
        )
    }
}

internal enum DatabaseEndpointRoute: Hashable {
    case databases(UUID)
    case schemas(DatabaseEndpoint, UUID)

    internal var connectionId: UUID {
        switch self {
        case .databases(let connectionId), .schemas(_, let connectionId):
            return connectionId
        }
    }

    // The row that opens this level, one level up.
    internal var rowID: DatabaseEndpointPickerRow.ID {
        switch self {
        case .databases(let connectionId): return connectionId.uuidString
        case .schemas(let endpoint, _): return endpoint.id
        }
    }

    // A level opened on a connection that left the list has nothing to show, so the picker goes back to
    // the connections.
    internal static func path(_ path: [DatabaseEndpointRoute], listing listed: Set<UUID>) -> [DatabaseEndpointRoute] {
        path.allSatisfy { listed.contains($0.connectionId) } ? path : []
    }
}
