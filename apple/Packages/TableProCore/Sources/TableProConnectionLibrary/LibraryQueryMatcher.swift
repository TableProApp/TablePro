import Foundation

public struct LibraryQueryMatcher: Sendable {
    /// How a typed word is read. An abbreviation is looked for only in short labels: the connection's name, its engine
    /// and its tags. In a host or a path, a few letters in order turn up by accident.
    public enum Reading: Sendable {
        case contained
        case abbreviated
    }

    public let query: LibraryQuery
    private let reading: Reading
    private let words: [String]
    private let tagNamesById: [UUID: String]
    private let graph: LibraryGroupGraph?

    public init<Tag: LibraryTagRepresentable>(
        query: LibraryQuery,
        tags: [Tag],
        groups graph: LibraryGroupGraph? = nil,
        reading: Reading = .contained
    ) {
        self.query = query
        self.reading = reading
        words = query.words
        self.graph = graph
        var names: [UUID: String] = [:]
        for tag in tags where names[tag.id] == nil {
            names[tag.id] = tag.name
        }
        tagNamesById = names
    }

    public func matchesText<Connection: LibraryConnectionRepresentable>(_ connection: Connection) -> Bool {
        guard !words.isEmpty else { return true }
        return everyWord(
            inLabels: [connection.name, connection.libraryTypeName] + connection.tagIds.compactMap { tagNamesById[$0] },
            inPlaces: [connection.host, connection.database, connection.username] + groupPath(connection.groupId)
        )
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
        !words.isEmpty && everyWord(inPlaces: [groupName])
    }

    public func matchesText(groupId: UUID) -> Bool {
        !words.isEmpty && everyWord(inPlaces: groupPath(groupId))
    }

    public func matches(_ entry: LibraryExternalEntry) -> Bool {
        guard query.tagIds.isEmpty else { return false }
        guard !words.isEmpty else { return true }
        return everyWord(inLabels: [entry.name, entry.typeName], inPlaces: [entry.host, entry.database, entry.username])
    }

    private func groupPath(_ groupId: UUID?) -> [String] {
        guard let groupId, let graph else { return [] }
        return graph.pathNames(to: groupId)
    }

    private func everyWord(inLabels labels: [String] = [], inPlaces places: [String]) -> Bool {
        words.allSatisfy { word in
            (labels + places).contains { $0.localizedCaseInsensitiveContains(word) }
                || (reading == .abbreviated && labels.contains { AbbreviationMatch.matches(word, in: $0) })
        }
    }
}
