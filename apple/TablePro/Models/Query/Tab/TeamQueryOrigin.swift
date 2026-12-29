//
//  TeamQueryOrigin.swift
//  TablePro
//

import Foundation
import TableProFFI

// The team's query a tab edits in place, as the team had it when the tab took it.
internal struct TeamQueryOrigin: Codable, Hashable, Sendable {
    let teamID: String
    let id: String
    var name: String
    var query: String
    var keyword: String?
    var folderID: String?
    var connectionID: String?
    var sortOrder: Int
    // Saved here and not taken by the team yet. The library shows the team's old text until then.
    var unsentQuery: String?

    init(_ query: TeamLibraryQuery) {
        teamID = query.teamID
        id = query.id
        name = query.name
        self.query = query.query
        keyword = query.keyword
        folderID = query.folderID
        connectionID = query.connectionID
        sortOrder = query.sortOrder
    }

    var rowID: String { TeamLibraryID.row(teamID: teamID, id: id) }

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

    func isDirty(_ text: String) -> Bool {
        !(text as NSString).isEqual(to: unsentQuery ?? query)
    }

    mutating func recordSave(of text: String, isSent: Bool) {
        if isSent {
            query = text
            unsentQuery = nil
        } else {
            unsentQuery = text
        }
    }

    // What the tab becomes when the team's query is `current` now, or nil to leave the person's own text alone.
    func following(_ current: TeamLibraryQuery, text: String) -> (origin: TeamQueryOrigin, text: String)? {
        let next = TeamQueryOrigin(current)
        guard next != self else { return nil }
        if (current.query as NSString).isEqual(to: text) { return (next, text) }
        guard unsentQuery == nil, !isDirty(text) else { return nil }
        return (next, current.query)
    }
}

extension TabQueryContent {
    var isTeamQueryDirty: Bool {
        teamOrigin?.isDirty(query) ?? false
    }

    // What Save would write back: the tab's file or the team's query.
    var isDocumentDirty: Bool {
        isFileDirty || isTeamQueryDirty
    }

    // A tab with a document of its own is named by it, and never reused for another.
    var hasDocument: Bool {
        sourceFileURL != nil || teamOrigin != nil
    }
}
