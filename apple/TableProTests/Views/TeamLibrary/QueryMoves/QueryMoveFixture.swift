//
//  QueryMoveFixture.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI

enum QueryMoveFixture {
    static let acme = "team_acme"
    static let beta = "team_beta"
    static let teams = [TeamLibraryTeam(id: acme, name: "Acme"), TeamLibraryTeam(id: beta, name: "Beta")]

    static func teamQuery(
        _ id: String,
        team: String = acme,
        name: String = "Orders",
        query: String = "select 1",
        folder: String? = nil,
        connection: String? = nil,
        canWrite: Bool = true
    ) -> TeamLibraryQuery {
        TeamLibraryQuery(
            id: id, name: name, query: query, keyword: nil, folderName: nil, lastWriter: nil,
            teamID: team, canWrite: canWrite, folderID: folder, connectionID: connection
        )
    }

    static func query(
        _ id: String,
        team: String = acme,
        name: String = "Orders",
        folder: String? = nil,
        canEdit: Bool = true,
        canWrite: Bool = true
    ) -> TeamLibraryNode {
        TeamLibraryNode(
            content: .query(teamQuery(id, team: team, name: name, folder: folder, canWrite: canWrite)),
            canEdit: canEdit
        )
    }

    static func teamFolder(_ id: String, team: String = acme, name: String = "Reports", parent: String? = nil) -> TeamLibraryFolder {
        TeamLibraryFolder(id: id, name: name, parentID: parent, teamID: team, canWrite: true)
    }

    static func folder(_ id: String, team: String = acme, children: [TeamLibraryNode] = []) -> TeamLibraryNode {
        TeamLibraryNode(content: .folder(teamFolder(id, team: team)), canEdit: true, children: children)
    }

    static func item(
        _ id: String,
        _ kind: TeamLibraryKindTag = .query,
        name: String = "Orders",
        folder: String? = nil,
        count: Int = 0,
        connections: Set<String> = [],
        hidden: Int = 0
    ) -> QueryMoveItem {
        QueryMoveItem(
            key: QueryItemKey(kind: kind, id: id),
            name: name,
            folderID: folder,
            queryCount: count,
            connectionIDs: connections,
            hiddenCount: hidden
        )
    }

    static func entry(
        _ id: String,
        _ state: QueryMoveStateTag,
        kind: TeamLibraryKindTag = .query,
        from: QueryPlace = .myQueries,
        to: QueryPlace = .team(acme),
        hasSource: Bool = true
    ) -> QueryMoveEntry {
        QueryMoveEntry(
            item: QueryItemKey(kind: kind, id: id), name: "Orders", from: from, to: to, hasSource: hasSource, state: state
        )
    }

    static func differs(
        sourceChanged: Bool = true,
        targetChanged: Bool = false,
        keepsBoth: Bool = false,
        newerFields: Bool = false
    ) -> QueryMoveStateTag {
        .differs(
            source: QueryCopyInfo(digest: "s", name: "Orders", query: "select 1", keyword: nil, connectionId: nil),
            target: QueryCopyInfo(digest: "t", name: "Orders", query: "select 2", keyword: nil, connectionId: nil),
            fields: ["query"],
            sourceChanged: sourceChanged,
            targetChanged: targetChanged,
            keepsBoth: keepsBoth,
            newerFields: newerFields
        )
    }
}
