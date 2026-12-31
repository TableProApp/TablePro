//
//  TeamLibraryContent.swift
//  TablePro
//

import Foundation
import TableProFFI

internal struct TeamLibraryTeam: Equatable, Identifiable, Sendable {
    let id: String
    let name: String
    // False when the team's policy turns password sync off (core ADR 0051, Policies).
    var syncsPasswords = true
    // Encrypted with no team key yet, and this account owns it: the first publish creates the keys.
    var createsKeys = false
    // Not the team's first vault, whose key an owner creates and whose people the web names.
    var isVault = false
}

internal struct TeamLibraryConnection: Equatable, Identifiable, Sendable {
    // The lowercase id, so a connection keeps its row whatever case the team stores it in. Two vaults can hold the same
    // one, so only `rowID` tells the copies apart.
    let id: String
    // Under an id of its own: the team's copy of a connection this Mac published has that connection's.
    let connection: DatabaseConnection
    let teamID: String
    // The role the core reports for this account in the team: owners, admins and editors write its library.
    let canWrite: Bool
    // Who last changed the team's copy and when, as the last pull named them; nil before a pull names anyone.
    var lastWriter: String?
    var lastChangedAt: Date?

    var rowID: String { TeamLibraryID.row(teamID: teamID, id: id) }
}

internal struct TeamLibraryQuery: Equatable, Identifiable, Sendable {
    let id: String
    let name: String
    let query: String
    let keyword: String?
    let folderName: String?
    let lastWriter: String?
    let teamID: String
    // As on `TeamLibraryConnection`.
    let canWrite: Bool
    var folderID: String?
    var connectionID: String?
    var sortOrder = 0

    // An id can be in two teams at once while a query moves (core ADR 0157).
    var rowID: String { TeamLibraryID.row(teamID: teamID, id: id) }

    // As the core takes it for an edit of the team's copy.
    var argument: TeamQueryArg {
        TeamQueryArg(
            id: id,
            name: name,
            query: query,
            keyword: keyword,
            folderId: folderID,
            connectionId: connectionID,
            sortOrder: Int64(sortOrder)
        )
    }
}

internal struct TeamLibraryFolder: Equatable, Identifiable, Sendable {
    let id: String
    let name: String
    let parentID: String?
    let teamID: String
    let canWrite: Bool
    var sortOrder = 0

    var rowID: String { TeamLibraryID.row(teamID: teamID, id: id) }
}

// A folder's and a query's fields as the team stores them (core ADR 0051, The library moves in).
internal struct TeamLibraryFolderData: Codable, Equatable, Sendable {
    var name: String
    var parentClientID: String?
    var sortOrder: Int

    enum CodingKeys: String, CodingKey {
        case name
        case parentClientID = "parent_client_id"
        case sortOrder = "sort_order"
    }

    init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        name = try container.decodeIfPresent(String.self, forKey: .name) ?? ""
        parentClientID = try container.decodeIfPresent(String.self, forKey: .parentClientID)
        sortOrder = try container.decodeIfPresent(Int.self, forKey: .sortOrder) ?? 0
    }
}

internal struct TeamLibraryQueryData: Codable, Equatable, Sendable {
    var name: String
    var query: String
    var keyword: String?
    var folderClientID: String?
    var connectionClientID: String?
    var sortOrder: Int

    enum CodingKeys: String, CodingKey {
        case name
        case query
        case keyword
        case folderClientID = "folder_client_id"
        case connectionClientID = "connection_client_id"
        case sortOrder = "sort_order"
    }

    init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        name = try container.decodeIfPresent(String.self, forKey: .name) ?? ""
        query = try container.decodeIfPresent(String.self, forKey: .query) ?? ""
        keyword = try container.decodeIfPresent(String.self, forKey: .keyword)
        folderClientID = try container.decodeIfPresent(String.self, forKey: .folderClientID)
        connectionClientID = try container.decodeIfPresent(String.self, forKey: .connectionClientID)
        sortOrder = try container.decodeIfPresent(Int.self, forKey: .sortOrder) ?? 0
    }
}

internal enum TeamLibraryID {
    static func of(_ id: UUID) -> String {
        id.uuidString.lowercased()
    }

    static func row(teamID: String, id: String) -> String {
        "\(teamID)/\(id)"
    }
}

// What the welcome window and the Favorites sidebar show: every item of every team this account reads.
internal struct TeamLibraryContent: Equatable, Sendable {
    var connections: [TeamLibraryConnection]
    var queries: [TeamLibraryQuery]
    var folders: [TeamLibraryFolder]

    static let empty = TeamLibraryContent(connections: [], queries: [])
    private static let connectionNamespace = UUID(uuid: (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0))

    init(connections: [TeamLibraryConnection], queries: [TeamLibraryQuery], folders: [TeamLibraryFolder] = []) {
        self.connections = connections
        self.queries = queries
        self.folders = folders
    }

    init(teams: [TeamLibraryTeamInfo]) {
        var connections: [String: TeamLibraryConnection] = [:]
        var queries: [String: TeamLibraryQuery] = [:]
        var allFolders: [String: TeamLibraryFolder] = [:]
        var taken: Set<String> = []
        // First vaults first, so a connection of theirs keeps the row it had before there were others.
        for team in teams.sorted(by: { ($0.vaultOf == nil ? 0 : 1, $0.teamId) < ($1.vaultOf == nil ? 0 : 1, $1.teamId) }) {
            let folders = Dictionary(
                team.items.compactMap { item -> (String, TeamLibraryFolderData)? in
                    guard item.kind == .folder, let folder = Self.decode(TeamLibraryFolderData.self, item) else { return nil }
                    return (item.id.lowercased(), folder)
                },
                uniquingKeysWith: { first, _ in first }
            )
            for (id, folder) in folders {
                let held = TeamLibraryFolder(
                    id: id,
                    name: folder.name,
                    parentID: folder.parentClientID?.lowercased(),
                    teamID: team.teamId,
                    canWrite: team.canWrite,
                    sortOrder: folder.sortOrder
                )
                allFolders[held.rowID] = held
            }
            for item in team.items {
                let id = item.id.lowercased()
                switch item.kind {
                case .connection:
                    let rowID = TeamLibraryID.row(teamID: team.teamId, id: id)
                    let isFirstCopy = team.vaultOf == nil && taken.insert(id).inserted
                    if let connection = Self.connection(item, rowKey: isFirstCopy ? id : rowID) {
                        connections[rowID] = TeamLibraryConnection(
                            id: id,
                            connection: connection,
                            teamID: team.teamId,
                            canWrite: team.canWrite,
                            lastWriter: Self.writer(of: item),
                            lastChangedAt: item.updatedAtMs.map { Date(timeIntervalSince1970: TimeInterval($0) / 1_000) }
                        )
                    }
                case .query:
                    guard let query = Self.decode(TeamLibraryQueryData.self, item) else { continue }
                    let folder = query.folderClientID.flatMap { folders[$0.lowercased()] }
                    let held = TeamLibraryQuery(
                        id: id,
                        name: query.name,
                        query: query.query,
                        keyword: query.keyword,
                        folderName: folder?.name,
                        lastWriter: Self.writer(of: item),
                        teamID: team.teamId,
                        canWrite: team.canWrite,
                        folderID: query.folderClientID?.lowercased(),
                        connectionID: query.connectionClientID,
                        sortOrder: query.sortOrder
                    )
                    queries[held.rowID] = held
                case .folder:
                    continue
                }
            }
        }
        self.connections = connections.values
            .sorted { ($0.connection.name.localizedLowercase, $0.rowID) < ($1.connection.name.localizedLowercase, $1.rowID) }
        self.queries = queries.values
            .sorted { lhs, rhs in
                let left = (lhs.folderName ?? "", lhs.sortOrder, lhs.name.localizedLowercase, lhs.rowID)
                let right = (rhs.folderName ?? "", rhs.sortOrder, rhs.name.localizedLowercase, rhs.rowID)
                return left < right
            }
        self.folders = allFolders.values
            .sorted { ($0.sortOrder, $0.name.localizedLowercase, $0.rowID) < ($1.sortOrder, $1.name.localizedLowercase, $1.rowID) }
    }

    func query(rowID: String) -> TeamLibraryQuery? {
        queries.first { $0.rowID == rowID }
    }

    func connection(rowID: UUID) -> TeamLibraryConnection? {
        connections.first { $0.connection.id == rowID }
    }

    // The server leaves the writer out when it names no one to this account.
    static func writer(of item: TeamLibraryItemInfo) -> String? {
        let name = item.updatedBy?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return name.isEmpty ? nil : name
    }

    static func wireKind(_ kind: TeamLibraryKindTag) -> String {
        switch kind {
        case .connection: "library_connection"
        case .folder: "library_folder"
        case .query: "library_query"
        }
    }

    private static func decode<Value: Decodable>(_ type: Value.Type, _ item: TeamLibraryItemInfo) -> Value? {
        try? JSONDecoder().decode(type, from: Data(item.fieldsJson.utf8))
    }

    // Another account wrote it. The core reads a kubectl or AWS SSM tunnel preset only once the person approved it,
    // never a custom command, startup commands or an executable path, and reads a copy whose SSH host ssh would refuse
    // as none. The row is never saved and asks before it signs in with a credential this Mac holds, its AWS profile and
    // kube context included, so its sign-in choice stays.
    private static func connection(_ item: TeamLibraryItemInfo, rowKey: String) -> DatabaseConnection? {
        guard var record = item.connection else { return nil }
        record.connection.id = LinkedFolderWatcher.stableId(namespace: connectionNamespace, key: rowKey).uuidString
        return LibraryRecordMapping.connection(record, isFavorite: false)
    }
}

internal enum TeamLibrarySyncStatus: Equatable, Sendable {
    case idle
    case syncing
    case synced(Date)
    case failed(TeamLibraryFailure)
}
