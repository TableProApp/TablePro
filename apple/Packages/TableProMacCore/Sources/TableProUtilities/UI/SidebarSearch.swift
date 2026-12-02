import Foundation

// A plain query matches object names and comments. A qualified one, `attendance.timesheet`, lets its containers
// decide which schemas may hold a match and matches only its last part, so `attendance.` lists everything in
// `attendance`. The whole text still matches as a plain name too, or a table named `audit.events` could not be found.
public struct SidebarSearch: Equatable, Sendable {
    public let text: String
    public let qualified: QualifiedSearchQuery?
    private let textQuery: SidebarNameQuery
    private let nameMatcher: SidebarNameQuery

    public init(_ text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespaces)
        let qualified = QualifiedSearchQuery(trimmed)
        self.text = trimmed
        self.qualified = qualified
        self.textQuery = SidebarNameQuery(trimmed)
        self.nameMatcher = SidebarNameQuery(qualified?.name ?? trimmed)
    }

    public var isEmpty: Bool {
        text.isEmpty
    }

    // Empty for `attendance.`, where every object in an admitted container matches.
    public var nameQuery: String {
        qualified?.name ?? text
    }

    public func matchesName(_ name: String) -> Bool {
        nameMatcher.tier(of: name) != nil
    }

    // The comment is read only when the name misses.
    public func matchesObject(
        named name: String,
        comment: @autoclosure () -> String? = nil,
        database: String?,
        schema: String?
    ) -> Bool {
        if matchesText(name, database: database, schema: schema) { return true }
        guard let comment = comment(), !comment.isEmpty else { return false }
        return matchesText(comment, database: database, schema: schema)
    }

    // What `matchesObject` then ranking by `nameQuery` decide, in one look at the name. A comment hit ranks after every name.
    public func rankTier(
        named name: String,
        comment: @autoclosure () -> String? = nil,
        database: String?,
        schema: String?
    ) -> SidebarNameMatchTier? {
        if let tier = nameTier(of: name, database: database, schema: schema) { return tier }
        guard let comment = comment(), !comment.isEmpty, matchesText(comment, database: database, schema: schema) else {
            return nil
        }
        return .comment
    }

    // The matching objects, exact names first, then prefixes, substrings and comments, each in arrival order.
    public func ranked<Element>(
        _ items: [Element],
        name: (Element) -> String,
        comment: (Element) -> String? = { _ in nil },
        database: String?,
        schema: (Element) -> String?
    ) -> [Element] {
        guard !isEmpty else { return items }
        var matches = SidebarRankedMatches<Element>()
        for item in items {
            let objectSchema = schema(item)
            if let tier = nameTier(of: name(item), database: database, schema: objectSchema) {
                matches.append(item, tier: tier)
            } else if let text = comment(item), !text.isEmpty, matchesText(text, database: database, schema: objectSchema) {
                matches.append(item, tier: .comment)
            }
        }
        return matches.elements
    }

    // Every container may hold a match for a plain query.
    public func admits(database: String?, schema: String?) -> Bool {
        guard let qualified else { return true }
        let location = QualifiedSearchQuery.location(database: database, schema: schema)
        guard let pairs = qualified.containerPairs(with: location) else { return false }
        return pairs.allSatisfy { SidebarNameFilter.matches(query: $0.query, candidate: $0.candidate) }
    }

    // The container answers by its own name for a plain query, or by being admitted when a qualified one asks for everything in it.
    public func matchesContainer(database: String?, schema: String) -> Bool {
        guard let qualified else { return SidebarNameFilter.matches(query: text, candidate: schema) }
        return qualified.name.isEmpty && admits(database: database, schema: schema)
    }

    private func nameTier(of name: String, database: String?, schema: String?) -> SidebarNameMatchTier? {
        guard qualified != nil else { return textQuery.tier(of: name) }
        guard let tier = nameMatcher.tier(of: name) else { return nil }
        if admits(database: database, schema: schema) || textQuery.tier(of: name) != nil { return tier }
        return nil
    }

    private func matchesText(_ candidate: String, database: String?, schema: String?) -> Bool {
        if textQuery.tier(of: candidate) != nil { return true }
        guard qualified != nil else { return false }
        return admits(database: database, schema: schema) && matchesName(candidate)
    }
}
