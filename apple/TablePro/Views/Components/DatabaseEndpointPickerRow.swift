//
//  DatabaseEndpointPickerRow.swift
//  TablePro
//

import Foundation

// One line of the endpoint chooser at any level, and what choosing it does.
internal struct DatabaseEndpointPickerRow: Identifiable {
    internal enum Choice {
        case open(DatabaseEndpointRoute)
        case pick(DatabaseEndpoint)
    }

    internal let id: String
    internal let title: String
    internal let help: String
    internal var connection: DatabaseConnection?
    // Why it can't be chosen; nil when it can.
    internal var reason: String?
    internal let choice: Choice

    internal var isEnabled: Bool { reason == nil }

    internal func isPick(of endpoint: DatabaseEndpoint?) -> Bool {
        guard case let .pick(own) = choice, let endpoint else { return false }
        return own.id == endpoint.id
    }

    // Whether the endpoint is this row or lies under it.
    private func leads(to endpoint: DatabaseEndpoint) -> Bool {
        switch choice {
        case .open(.databases(let connectionId)):
            return connectionId == endpoint.connectionId
        case .open(.schemas(let own, _)):
            return own.connectionId == endpoint.connectionId && own.database == endpoint.database
        case .pick:
            return isPick(of: endpoint)
        }
    }
}

@MainActor
internal extension DatabaseEndpointPickerRow {
    static func connections(
        _ connections: [DatabaseConnection],
        side: DatabaseEndpointSide
    ) -> [DatabaseEndpointPickerRow] {
        connections.map { connection in
            let reason = side == .target
                ? DatabaseEndpoint.from(connection: connection).ineligibleAsTargetReason
                : nil
            return DatabaseEndpointPickerRow(
                id: connection.id.uuidString,
                title: connection.name,
                help: reason ?? connection.name,
                connection: connection,
                reason: reason,
                choice: .open(.databases(connection.id))
            )
        }
    }

    // A connection that lists no databases, such as one to a file, has itself to choose.
    static func databases(
        _ names: [String],
        of connection: DatabaseConnection,
        opensSchemas: Bool
    ) -> [DatabaseEndpointPickerRow] {
        let base = DatabaseEndpoint.from(connection: connection)
        guard !names.isEmpty else {
            return [picking(base, title: base.databaseLabel.isEmpty ? connection.name : base.databaseLabel)]
        }
        return names.map { name in
            let endpoint = base.withDatabase(name, label: DatabaseEndpoint.label(for: name, type: connection.type))
            guard opensSchemas else { return picking(endpoint, title: endpoint.databaseLabel) }
            return DatabaseEndpointPickerRow(
                id: endpoint.id,
                title: endpoint.databaseLabel,
                help: endpoint.fullDescription,
                choice: .open(.schemas(endpoint, connection.id))
            )
        }
    }

    static func schemas(_ names: [String], of endpoint: DatabaseEndpoint) -> [DatabaseEndpointPickerRow] {
        names.map { picking(endpoint.withSchema($0), title: $0) }
    }

    private static func picking(_ endpoint: DatabaseEndpoint, title: String) -> DatabaseEndpointPickerRow {
        DatabaseEndpointPickerRow(id: endpoint.id, title: title, help: endpoint.fullDescription, choice: .pick(endpoint))
    }

    static func matching(_ rows: [DatabaseEndpointPickerRow], query: String) -> [DatabaseEndpointPickerRow] {
        let query = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return rows }
        return rows.filter { $0.title.localizedCaseInsensitiveContains(query) }
    }

    // The row Return takes: the one moved to, or else the one already chosen, or else the first that can be.
    static func highlight(
        _ id: ID?,
        in rows: [DatabaseEndpointPickerRow],
        current: DatabaseEndpoint?
    ) -> ID? {
        let choices = rows.filter(\.isEnabled)
        if let id, choices.contains(where: { $0.id == id }) { return id }
        if let current, let row = choices.first(where: { $0.leads(to: current) }) { return row.id }
        return choices.first?.id
    }

    // Steps over the rows that can't be chosen, and stops at either end.
    static func moved(from id: ID?, by offset: Int, in rows: [DatabaseEndpointPickerRow]) -> ID? {
        let choices = rows.filter(\.isEnabled)
        guard let index = choices.firstIndex(where: { $0.id == id }) else { return choices.first?.id }
        return choices[min(max(index + offset, 0), choices.count - 1)].id
    }
}
