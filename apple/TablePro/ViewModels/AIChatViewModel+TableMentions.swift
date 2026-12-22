//
//  AIChatViewModel+TableMentions.swift
//  TablePro
//

import Combine
import Foundation

struct TableMentionIndex: Sendable {
    static let empty = TableMentionIndex(sortedNames: [], baseTableNames: [])

    // Every kind the catalog lists, since a mention may name a view or a sequence.
    let names: [String]
    // Only the tables that hold rows of their own, in the same order: a suggested question about a table's rows or its
    // relations reads wrong for its own sequence, and a sequence sorts right after its table.
    let baseTableNames: [String]
    private let foldedNames: [[UInt8]?]

    private init(sortedNames: [String], baseTableNames: [String]) {
        names = sortedNames
        self.baseTableNames = baseTableNames
        foldedNames = sortedNames.map(Self.asciiFolded)
    }

    init(tables: [TableInfo]) {
        let inOrder: ([String]) -> [String] = { names in
            var seen = Set<String>()
            return names.filter { seen.insert($0).inserted }
                .sorted { $0.localizedStandardCompare($1) == .orderedAscending }
        }
        let baseTables = tables.filter { $0.type == .table || $0.type == .partitionedTable }
        self.init(sortedNames: inOrder(tables.map(\.name)), baseTableNames: inOrder(baseTables.map(\.name)))
    }

    // Sorting and folding a large catalog takes up to a second.
    @concurrent
    static func build(from tables: [TableInfo]) async -> TableMentionIndex {
        TableMentionIndex(tables: tables)
    }

    // Prefix matches first, shortest first so "@ord" offers orders before order_items, then matches at a word start,
    // then any substring, in name order: an alphabetical list put order_items and order_totals above orders.
    func names(matching query: String, limit: Int) -> [String] {
        guard limit > 0 else { return [] }
        guard !query.isEmpty else { return Array(names.prefix(limit)) }
        let needle = Self.asciiFolded(query)
        var prefixed: [String] = []
        var later: [[String]] = [[], []]
        for offset in names.indices {
            let rank = if let needle, let haystack = foldedNames[offset] {
                Self.rank(haystack, needle)
            } else {
                MentionRank.rank(names[offset], query: query)
            }
            switch rank {
            case 0?: prefixed.append(names[offset])
            case let tier? where later[tier - 1].count < limit: later[tier - 1].append(names[offset])
            default: continue
            }
        }
        // A stable sort keeps name order among names of one length.
        let shortestFirst = prefixed.enumerated()
            .sorted { ($0.element.count, $0.offset) < ($1.element.count, $1.offset) }
            .map(\.element)
        return Array((shortestFirst + later.joined()).prefix(limit))
    }

    // Only ASCII folds one character for one; `ß` folds to `ss` and a byte search would match `weis`.
    private static func asciiFolded(_ text: String) -> [UInt8]? {
        guard text.utf8.allSatisfy({ $0 < 0x80 }) else { return nil }
        let folded = Array(text.folding(options: .caseInsensitive, locale: .current).utf8)
        return folded.allSatisfy { $0 < 0x80 } ? folded : nil
    }

    private static func rank(_ haystack: [UInt8], _ needle: [UInt8]) -> Int? {
        guard let first = needle.first else { return 0 }
        guard needle.count <= haystack.count else { return nil }
        var best: Int?
        for start in 0...(haystack.count - needle.count) where haystack[start] == first {
            var matched = 1
            while matched < needle.count, haystack[start + matched] == needle[matched] {
                matched += 1
            }
            guard matched == needle.count else { continue }
            if start == 0 { return 0 }
            if MentionRank.separators.contains(haystack[start - 1]) { return 1 }
            best = 2
        }
        return best
    }
}

// The tier a name falls in for a typed query: 0 prefix, 1 word start, 2 substring, nil no match.
enum MentionRank {
    static let separators: Set<UInt8> = Set("_ .-$".utf8)

    static func rank(_ name: String, query: String) -> Int? {
        guard !query.isEmpty else { return 0 }
        let options: String.CompareOptions = [.caseInsensitive]
        guard let first = name.range(of: query, options: options, locale: .current) else { return nil }
        if first.lowerBound == name.startIndex { return 0 }
        var searchStart = name.startIndex
        while let match = name.range(of: query, options: options, range: searchStart..<name.endIndex, locale: .current) {
            if match.lowerBound > name.startIndex,
               let scalar = name[name.index(before: match.lowerBound)].asciiValue,
               separators.contains(scalar) {
                return 1
            }
            searchStart = name.index(after: match.lowerBound)
        }
        return 2
    }
}

extension AIChatViewModel {
    static let mentionMenuTableLimit = 100

    var mentionMenuTableNames: [String] {
        Array(tableMentions.names.prefix(Self.mentionMenuTableLimit))
    }

    var hasUnlistedMentionTables: Bool {
        tableMentions.names.count > Self.mentionMenuTableLimit
    }

    // A schema load on another connection leaves this session's tables as they were.
    func trackTableMentions() {
        if tableMentionObservation == nil {
            tableMentionObservation = services.schemaService.$generations
                .combineLatest($connection.map { $0?.id })
                .map { generations, connectionId in
                    CatalogGeneration(connectionId: connectionId, generation: connectionId.flatMap { generations[$0] })
                }
                .removeDuplicates()
                .receive(on: RunLoop.main)
                .sink { [weak self] _ in self?.refreshTableMentions() }
        }
        refreshTableMentions()
    }

    func refreshTableMentions() {
        let current = tables
        guard !Self.sameNames(current, tableMentionSource) else { return }
        tableMentionSource = current
        tableMentionBuild?.cancel()
        tableMentionBuild = Task { [weak self] in
            let index = await TableMentionIndex.build(from: current)
            guard !Task.isCancelled, let self else { return }
            self.tableMentions = index
            self.tableMentionBuild = nil
        }
    }

    // A reload hands over a new array of the same tables. Only the names show in a mention, and the kind decides which
    // of them a suggested question names.
    private static func sameNames(_ lhs: [TableInfo], _ rhs: [TableInfo]) -> Bool {
        lhs.count == rhs.count && lhs.indices.allSatisfy { lhs[$0].name == rhs[$0].name && lhs[$0].type == rhs[$0].type }
    }
}

private struct CatalogGeneration: Equatable {
    let connectionId: UUID?
    let generation: Int?
}
