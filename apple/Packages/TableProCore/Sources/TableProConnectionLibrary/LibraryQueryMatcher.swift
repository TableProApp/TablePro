import Foundation

public struct LibraryQueryMatcher: Sendable {
    private struct QueryWord: Sendable {
        let raw: String
        let foldedCharacters: [Character]

        init(_ raw: String) {
            self.raw = raw
            foldedCharacters = Array(raw.lowercased())
        }
    }

    public let query: LibraryQuery
    private let words: [QueryWord]
    private let tagNamesById: [UUID: String]
    private let graph: LibraryGroupGraph?

    public init<Tag: LibraryTagRepresentable>(query: LibraryQuery, tags: [Tag], groups graph: LibraryGroupGraph? = nil) {
        self.query = query
        words = query.words.map(QueryWord.init)
        self.graph = graph
        var names: [UUID: String] = [:]
        for tag in tags where names[tag.id] == nil {
            names[tag.id] = tag.name
        }
        tagNamesById = names
    }

    public func matchesText<Connection: LibraryConnectionRepresentable>(_ connection: Connection) -> Bool {
        guard !words.isEmpty else { return true }
        // Names, engine names, and tags are short labels where abbreviations like "fw" or "pdb" help.
        // Hosts, file-backed database paths, usernames, and group paths stay substring-only so short
        // queries do not match incidental letters or expand an entire group through its children.
        let fuzzyFields = [
            connection.name,
            connection.libraryTypeName
        ] + connection.tagIds.compactMap { tagNamesById[$0] }
        let substringFields = [
            connection.host,
            connection.database,
            connection.username
        ] + groupPath(connection.groupId)
        return everyWord(fuzzyFields: fuzzyFields, substringFields: substringFields)
    }

    public func matchesTags<Connection: LibraryConnectionRepresentable>(_ connection: Connection) -> Bool {
        guard !query.tagIds.isEmpty else { return true }
        let ids = Set(connection.tagIds)
        switch query.tagMatch {
        case .any:
            return !query.tagIds.isDisjoint(with: ids)
        case .all:
            return query.tagIds.isSubset(of: ids)
        }
    }

    public func matches<Connection: LibraryConnectionRepresentable>(_ connection: Connection) -> Bool {
        matchesTags(connection) && matchesText(connection)
    }

    public func matchesText(groupName: String) -> Bool {
        !words.isEmpty && everyWord(inSubstringFields: [groupName])
    }

    public func matchesText(groupId: UUID) -> Bool {
        !words.isEmpty && everyWord(inSubstringFields: groupPath(groupId))
    }

    public func matches(_ entry: LibraryExternalEntry) -> Bool {
        guard query.tagIds.isEmpty else { return false }
        guard !words.isEmpty else { return true }
        return everyWord(
            fuzzyFields: [entry.name, entry.typeName],
            substringFields: [entry.host, entry.database, entry.username]
        )
    }

    private func groupPath(_ groupId: UUID?) -> [String] {
        guard let groupId, let graph else { return [] }
        return graph.pathNames(to: groupId)
    }

    private func everyWord(inSubstringFields fields: [String]) -> Bool {
        everyWord(fuzzyFields: [], substringFields: fields)
    }

    private func everyWord(fuzzyFields: [String], substringFields: [String]) -> Bool {
        words.allSatisfy { word in
            fuzzyFields.contains { matchesFuzzy(word, in: $0) }
                || substringFields.contains { $0.localizedCaseInsensitiveContains(word.raw) }
        }
    }

    private func matchesFuzzy(_ word: QueryWord, in candidate: String) -> Bool {
        if candidate.localizedCaseInsensitiveContains(word.raw) {
            return true
        }
        let needle = word.foldedCharacters
        guard !needle.isEmpty, !candidate.isEmpty else { return false }
        var needleIndex = 0
        for character in candidate.lowercased() where character == needle[needleIndex] {
            needleIndex += 1
            if needleIndex == needle.count {
                return true
            }
        }
        return false
    }
}
