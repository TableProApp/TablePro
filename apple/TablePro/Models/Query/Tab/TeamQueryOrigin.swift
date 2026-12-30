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
    // The SQL this tab sent last, when the team turned it down.
    private(set) var refusedQuery: String?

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

    var refusedArgument: TeamQueryArg? {
        guard let refusedQuery else { return nil }
        var refused = argument
        refused.query = refusedQuery
        return refused
    }

    func isDirty(_ text: String) -> Bool {
        !(text as NSString).isEqual(to: query)
    }

    // The library shows a save at once, sent or not, so the next one starts from it.
    mutating func recordSave(of text: String) {
        query = text
        refusedQuery = nil
    }

    mutating func recordRefusal(of text: String) {
        refusedQuery = text
    }

    // What the tab becomes when the team's query is `current` now, or nil to leave the person's own text alone. While the
    // team doesn't have the last save, `current` can be that same text and says nothing about it.
    func following(_ current: TeamLibraryQuery, text: String, hold: TeamQueryHold?) -> (origin: TeamQueryOrigin, text: String)? {
        guard hold == nil else { return nil }
        let next = TeamQueryOrigin(current)
        guard next != self else { return nil }
        if (current.query as NSString).isEqual(to: text) { return (next, text) }
        guard !isDirty(text) else { return nil }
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
