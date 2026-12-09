//
//  ConnectionEngineCatalog.swift
//  TablePro
//

import Foundation

struct ConnectionEngine: Hashable, Sendable {
    let type: DatabaseType
    let name: String
    let detail: String?
    let category: DatabaseCategory
    let opensLocalFile: Bool
    // Read once when the list is made, so a row does not move when its install finishes.
    let needsInstall: Bool

    init(
        type: DatabaseType,
        name: String,
        detail: String?,
        category: DatabaseCategory,
        opensLocalFile: Bool,
        needsInstall: Bool = false
    ) {
        self.type = type
        self.name = name
        self.detail = detail
        self.category = category
        self.opensLocalFile = opensLocalFile
        self.needsInstall = needsInstall
    }

    init(type: DatabaseType) {
        self.init(type: type, needsInstall: false)
    }

    init(type: DatabaseType, needsInstall: Bool) {
        let snapshot = PluginMetadataRegistry.shared.snapshot(for: type)
        self.init(
            type: type,
            name: snapshot?.displayName ?? type.rawValue,
            detail: type.tagline,
            category: type.category,
            opensLocalFile: snapshot?.capabilities.localFilePathField != nil,
            needsInstall: needsInstall
        )
    }
}

// No metadata ranks engines by use, so the leading section is the relational category, not "Popular".
enum ConnectionEngineSection: CaseIterable, Hashable, Sendable {
    case relational
    case files
    case cloud
    case analytics
    case keyValueAndDocument
    case other

    var title: String {
        switch self {
        case .relational: String(localized: "Relational")
        case .files: String(localized: "Files")
        case .cloud: String(localized: "Cloud")
        case .analytics: String(localized: "Analytics")
        case .keyValueAndDocument: String(localized: "Key-Value and Document")
        case .other: String(localized: "Other")
        }
    }

    // Cloud wins over Files: libSQL and Turso can open a local replica, but their metadata files them as services.
    init(_ engine: ConnectionEngine) {
        if engine.category == .cloud {
            self = .cloud
            return
        }
        if engine.opensLocalFile {
            self = .files
            return
        }
        switch engine.category {
        case .relational: self = .relational
        case .analytical: self = .analytics
        case .cloud: self = .cloud
        case .keyValue, .document, .wideColumn: self = .keyValueAndDocument
        case .coordination, .streaming, .other: self = .other
        }
    }
}

struct ConnectionEngineCatalog: Sendable {
    struct Group: Hashable, Sendable {
        let section: ConnectionEngineSection
        let engines: [ConnectionEngine]
    }

    let engines: [ConnectionEngine]

    // The first entry for a type wins, so a type listed twice still shows once.
    init(engines: [ConnectionEngine]) {
        var seen: Set<DatabaseType> = []
        self.engines = engines.filter { seen.insert($0.type).inserted }
    }

    func engine(for type: DatabaseType) -> ConnectionEngine? {
        engines.first { $0.type == type }
    }

    func name(for type: DatabaseType) -> String {
        engine(for: type)?.name ?? type.rawValue
    }

    // While searching, the best match leads: its section first, and within a section the closer names first.
    func groups(matching query: String) -> [Group] {
        let query = Self.normalized(query)
        let matched = engines.compactMap { engine in
            Self.rank(of: engine, for: query).map { (engine: engine, rank: $0) }
        }
        let bySection = Dictionary(grouping: matched) { ConnectionEngineSection($0.engine) }
        let order = ConnectionEngineSection.allCases
        let ranked = bySection.map { section, entries in
            let sorted = entries.sorted { lhs, rhs in
                lhs.rank == rhs.rank ? Self.precedes(lhs.engine, rhs.engine) : lhs.rank < rhs.rank
            }
            return (section: section, entries: sorted)
        }
        return ranked
            .sorted { lhs, rhs in
                let left = lhs.entries.first?.rank ?? .max
                let right = rhs.entries.first?.rank ?? .max
                guard left == right else { return left < right }
                return (order.firstIndex(of: lhs.section) ?? 0) < (order.firstIndex(of: rhs.section) ?? 0)
            }
            .map { Group(section: $0.section, engines: $0.entries.map(\.engine)) }
    }

    // Return would commit what this names: a name match, never a detail or section hit among several, since that
    // would pick a driver the user never looked at. A sole result is unambiguous whatever matched.
    func bestMatch(for query: String) -> DatabaseType? {
        let query = Self.normalized(query)
        guard !query.isEmpty else { return nil }
        let ordered = groups(matching: query).flatMap(\.engines)
        if let first = ordered.first, let rank = Self.rank(of: first, for: query), rank < Self.otherMatch {
            return first.type
        }
        return ordered.count == 1 ? ordered.first?.type : nil
    }

    private static let otherMatch = 3

    // 0 the exact name, 1 a name prefix, 2 inside the name, 3 the detail, category or section; nil no match.
    static func rank(of engine: ConnectionEngine, for query: String) -> Int? {
        guard !query.isEmpty else { return 0 }
        let name = engine.name.lowercased()
        if name == query { return 0 }
        if name.hasPrefix(query) { return 1 }
        if name.contains(query) { return 2 }
        let others = [engine.detail, engine.category.displayName, ConnectionEngineSection(engine).title]
        if others.contains(where: { $0?.lowercased().contains(query) == true }) { return otherMatch }
        return nil
    }

    private static func normalized(_ query: String) -> String {
        query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    }

    // An engine that works now comes before one that needs a download, then by name.
    private static func precedes(_ lhs: ConnectionEngine, _ rhs: ConnectionEngine) -> Bool {
        if lhs.needsInstall != rhs.needsInstall {
            return !lhs.needsInstall
        }
        switch lhs.name.localizedStandardCompare(rhs.name) {
        case .orderedAscending: true
        case .orderedDescending: false
        case .orderedSame: lhs.type.rawValue < rhs.type.rawValue
        }
    }
}

enum ConnectionURLDetection {
    typealias Parse = (String) -> Result<ParsedConnectionURL, ConnectionURLParseError>

    // A clipboard often carries a trailing newline or a second line; the URL is the first line with text on it.
    static func detect(in text: String, parse: Parse = ConnectionURLParser.parse) -> ParsedConnectionURL? {
        let line = text
            .split(whereSeparator: \.isNewline)
            .lazy
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .first { !$0.isEmpty }
        guard let line, !line.contains(where: \.isWhitespace) else { return nil }
        if case .success(let parsed) = parse(line) {
            return parsed
        }
        return nil
    }
}
