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

    internal var body: some View {
        NavigationStack(path: $path) {
            connectionList
                .navigationTitle(side.title)
                .navigationDestination(for: DatabaseEndpointRoute.self) { route in
                    destination(route)
                }
        }
        .frame(width: Self.contentSize.width, height: Self.contentSize.height)
        .onAppear { connections = ConnectionScope.shared.connections }
        // A sync pull or a switch from the menu bar can change the list under an open popover.
        .onReceive(ConnectionScope.shared.scopedSetChanged) { _ in
            connections = ConnectionScope.shared.connections
            let kept = DatabaseEndpointRoute.path(path, listing: Set(connections.map(\.id)))
            if kept != path {
                path = kept
            }
        }
        /// Each level filters its own list, so moving between them starts clean rather than
        /// arriving at a database list already narrowed by a connection's name.
        .onChange(of: path) { _ in filter = "" }
    }

    // MARK: - Search

    /// A server answers with hundreds of databases and the picker is 320 points wide, so scrolling
    /// is not a way to find one. `NSSearchField` rather than a text field: it brings the clear
    /// button and it takes Escape itself, so clearing a filter never closes the popover.
    private func searchable(_ list: some View, prompt: String) -> some View {
        VStack(spacing: 0) {
            NativeSearchField(
                text: $filter,
                placeholder: prompt,
                controlSize: .small,
                accessibilityIdentifier: "database-endpoint-search"
            )
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            Divider()
            list
        }
    }

    private func matches(_ value: String) -> Bool {
        let query = filter.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return true }
        return value.localizedCaseInsensitiveContains(query)
    }

    private var noMatchesPane: some View {
        UnavailableStateView {
            Label("No Matches", systemImage: "magnifyingglass")
        } description: {
            Text("Nothing here matches the search.")
        }
    }

    // MARK: - Connections

    private var connectionList: some View {
        Group {
            if connections.isEmpty {
                UnavailableStateView {
                    Label("No Saved Connections", systemImage: "externaldrive.badge.questionmark")
                } description: {
                    Text("Add a connection first.")
                }
            } else {
                searchable(matchingConnectionList, prompt: String(localized: "Search Connections"))
            }
        }
    }

    @ViewBuilder
    private var matchingConnectionList: some View {
        let matching = connections.filter { matches($0.name) }
        if matching.isEmpty {
            noMatchesPane
        } else {
            List(matching) { connection in
                connectionRow(connection)
            }
            .listStyle(.inset)
            .accessibilityLabel(String(localized: "Connections"))
        }
    }

    @ViewBuilder
    private func connectionRow(_ connection: DatabaseConnection) -> some View {
        let endpoint = DatabaseEndpoint.from(connection: connection)
        if side == .target, let reason = endpoint.ineligibleAsTargetReason {
            Label {
                VStack(alignment: .leading, spacing: 1) {
                    Text(connection.name)
                    Text(reason)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            } icon: {
                swatch(connection)
                    .opacity(0.5)
            }
            .foregroundStyle(.tertiary)
        } else {
            NavigationLink(value: DatabaseEndpointRoute.databases(connection.id)) {
                Label {
                    Text(connection.name)
                } icon: {
                    swatch(connection)
                }
            }
        }
    }

    // MARK: - Databases and schemas

    @ViewBuilder
    private func destination(_ route: DatabaseEndpointRoute) -> some View {
        switch route {
        case let .databases(connectionId):
            if let connection = connections.first(where: { $0.id == connectionId }) {
                databaseList(connection)
                    .navigationTitle(connection.name)
                    .task { await model.loadDatabases(for: connection) }
            }
        case let .schemas(endpoint, connectionId):
            if let connection = connections.first(where: { $0.id == connectionId }) {
                schemaList(endpoint, connection: connection)
                    .navigationTitle(endpoint.databaseLabel)
                    .task { await model.loadSchemas(for: endpoint, connection: connection) }
            }
        }
    }

    @ViewBuilder
    private func databaseList(_ connection: DatabaseConnection) -> some View {
        switch model.databases(for: connection.id) {
        case .loading:
            loadingPane
        case let .failed(message):
            failurePane(message, fallback: knownDatabase(of: connection)) {
                await model.loadDatabases(for: connection, reload: true)
            }
        case let .loaded(names):
            let base = DatabaseEndpoint.from(connection: connection)
            if names.isEmpty {
                List {
                    endpointRow(base, title: base.databaseLabel.isEmpty ? connection.name : base.databaseLabel)
                }
                .listStyle(.inset)
                .accessibilityLabel(String(localized: "Databases"))
            } else {
                searchable(
                    matchingDatabaseList(names, base: base, connection: connection),
                    prompt: String(localized: "Search Databases")
                )
            }
        }
    }

    @ViewBuilder
    private func matchingDatabaseList(
        _ names: [String],
        base: DatabaseEndpoint,
        connection: DatabaseConnection
    ) -> some View {
        let matching = names.filter { matches(label($0, connection)) }
        if matching.isEmpty {
            noMatchesPane
        } else {
            List(matching, id: \.self) { name in
                databaseRow(base.withDatabase(name, label: label(name, connection)), connection: connection)
            }
            .listStyle(.inset)
            .accessibilityLabel(String(localized: "Databases"))
        }
    }

    @ViewBuilder
    private func databaseRow(_ endpoint: DatabaseEndpoint, connection: DatabaseConnection) -> some View {
        if PluginManager.shared.supportsSchemaSwitching(for: connection.type) {
            NavigationLink(value: DatabaseEndpointRoute.schemas(endpoint, connection.id)) {
                Text(endpoint.databaseLabel)
            }
        } else {
            endpointRow(endpoint, title: endpoint.databaseLabel)
        }
    }

    /// There is deliberately no "All schemas". Comparing every schema at once reads two schemas'
    /// same-named tables as one object, and the generated ALTER carries no schema of its own, so it
    /// would land on whichever schema the connection happens to be on.
    @ViewBuilder
    private func schemaList(_ endpoint: DatabaseEndpoint, connection: DatabaseConnection) -> some View {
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
                searchable(matchingSchemaList(names, endpoint: endpoint), prompt: String(localized: "Search Schemas"))
            }
        }
    }

    @ViewBuilder
    private func matchingSchemaList(_ names: [String], endpoint: DatabaseEndpoint) -> some View {
        let matching = names.filter { matches($0) }
        if matching.isEmpty {
            noMatchesPane
        } else {
            List(matching, id: \.self) { name in
                endpointRow(endpoint.withSchema(name), title: name)
            }
            .listStyle(.inset)
            .accessibilityLabel(String(localized: "Schemas"))
        }
    }

    private func endpointRow(_ endpoint: DatabaseEndpoint, title: String) -> some View {
        Button {
            onPick(endpoint)
            dismiss()
        } label: {
            HStack {
                Text(title)
                Spacer(minLength: 8)
                if current?.id == endpoint.id {
                    Image(systemName: "checkmark")
                        .foregroundStyle(.secondary)
                        .accessibilityLabel(String(localized: "Selected"))
                }
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .help(endpoint.fullDescription)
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
        path.append(.schemas(endpoint, endpoint.connectionId))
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

    private func label(_ database: String, _ connection: DatabaseConnection) -> String {
        DatabaseEndpoint.label(for: database, type: connection.type)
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

    // A level opened on a connection that left the list has nothing to show, so the picker goes back to
    // the connections.
    internal static func path(_ path: [DatabaseEndpointRoute], listing listed: Set<UUID>) -> [DatabaseEndpointRoute] {
        path.allSatisfy { listed.contains($0.connectionId) } ? path : []
    }
}
