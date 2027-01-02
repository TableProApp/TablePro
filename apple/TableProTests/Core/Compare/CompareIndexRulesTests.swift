//
//  CompareIndexRulesTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct CompareIndexRulesTests {
    private typealias Storage = CompareSyncEngineFamily.IndexStorage

    private static let table = PluginTableInfo(name: "orders", schema: nil, comment: nil)

    private static func snapshot(_ spelling: String?, descending: [String]? = nil) -> TableStructureSnapshot {
        TableStructureSnapshot.from(
            table: table,
            columns: [PluginColumnInfo(name: "a", dataType: "int"), PluginColumnInfo(name: "b", dataType: "int")],
            indexes: [PluginIndexInfo(
                name: "i_ab", columns: ["a", "b"], type: "BTREE", expressions: nil, includedColumns: nil,
                ddlMethodAndKeys: spelling, ddlWhereClause: nil, isValid: nil, descendingColumns: descending, isConstraint: nil
            )],
            foreignKeys: []
        )
    }

    private static let plain = snapshot(nil)
    private static let hidden = snapshot("(`a`, `b`) USING BTREE INVISIBLE")
    private static let ordered = snapshot("(`a`, `b` DESC) USING BTREE COMMENT 'by b' INVISIBLE", descending: ["b"])

    private static func rules(_ source: Storage, _ target: Storage) -> CompareIndexRules {
        CompareIndexRules(source: source, target: target)
    }

    private static let current = Storage(keyOrder: .stored, hidesIndexes: true)
    private static let older = Storage(keyOrder: .ignored, hidesIndexes: false)
    private static let unknown = Storage(keyOrder: .unknown, hidesIndexes: false)

    private static func compare(
        _ source: TableStructureSnapshot,
        _ target: TableStructureSnapshot,
        _ rules: CompareIndexRules,
        options: StructureCompareOptions = .default
    ) -> TableDiffResult {
        let (source, target) = (rules.written(source), rules.written(target))
        let result = StructureDiffEngine(options: options)
            .compareTable(source: rules.compared(source), target: rules.compared(target))
        return rules.restoringIndexes(in: result, from: [source, target])
    }

    private static func added(_ result: TableDiffResult) -> PluginIndexDefinition? {
        result.changes.lazy.compactMap { change -> PluginIndexDefinition? in
            guard case .addIndex(let index) = change else { return nil }
            return index.toPlugin()
        }.first
    }

    private static func dropped(_ result: TableDiffResult) -> EditableIndexDefinition? {
        result.changes.lazy.compactMap { change -> EditableIndexDefinition? in
            guard case .deleteIndex(let index) = change else { return nil }
            return index
        }.first
    }

    @Test("A hidden index and one in use are different, and the script gets the source's word")
    func visibilityIsADifference() {
        let rules = Self.rules(Self.current, Self.current)
        let result = Self.compare(Self.hidden, Self.plain, rules)
        #expect(Self.added(result)?.ddlMethodAndKeys == "(`a`, `b`) USING BTREE INVISIBLE")
        #expect(Self.compare(Self.plain, Self.hidden, rules).changes.count == 2)
        #expect(Self.compare(Self.snapshot("(`a`, `b`) USING BTREE IGNORED"), Self.hidden, rules).status == .identical)
        #expect(rules.notice(for: [Self.hidden, Self.ordered]) == nil)
        #expect(rules == .everything)
        #expect(TableDefinitionRenderer.indexLines(for: Self.ordered.indexes)
            == ["INDEX i_ab (a, b DESC) USING BTREE COMMENT 'by b' INVISIBLE"])
    }

    @Test("Against a server that may not hide an index, hidden or not is no difference, and the bar says so")
    func visibilityIsLeftOut() {
        for target in [Self.older, Self.unknown] {
            let rules = Self.rules(Self.current, target)
            #expect(Self.compare(Self.hidden, Self.plain, rules).status == .identical)
            #expect(rules.notice(for: [Self.hidden])?.title == "Index Visibility Not Compared")
            #expect(rules.notice(for: [Self.plain]) == nil)
        }
    }

    @Test("A comment is a difference only when comments are compared")
    func commentFollowsTheOption() {
        let commented = Self.snapshot("(`a`, `b`) USING BTREE COMMENT 'it''s'")
        #expect(Self.compare(commented, Self.plain, .everything).status == .identical)
        var options = StructureCompareOptions.default
        options.ignoreCommentsAndOwners = false
        let result = Self.compare(commented, Self.plain, .everything, options: options)
        #expect(Self.added(result)?.ddlMethodAndKeys == "(`a`, `b`) USING BTREE COMMENT 'it''s'")
        #expect(Self.compare(commented, commented, .everything, options: options).status == .identical)
    }

    @Test("An unknown server's order isn't compared, and DESC is still written")
    func unknownServerGetsTheOrder() {
        let rules = Self.rules(Self.current, Self.unknown)
        let ascending = Self.snapshot("(`a`, `b`) USING BTREE COMMENT 'by b' INVISIBLE")
        #expect(Self.compare(Self.ordered, ascending, rules).status == .identical)

        var target = EditableIndexDefinition.from(ascending.indexes[0].toIndexInfo())
        target.isUnique = true
        let other = TableStructureSnapshot(name: "orders", columns: ascending.columns, indexes: [target])
        let result = Self.compare(Self.ordered, other, rules)
        #expect(Self.added(result)?.ddlMethodAndKeys == "(`a`, `b` DESC) USING BTREE COMMENT 'by b' INVISIBLE")
        #expect(Self.added(result)?.descendingColumns == ["b"])
        #expect(Self.dropped(result)?.isHidden == true)
        #expect(rules.written(Self.ordered) == Self.ordered)
        #expect(rules.notice(for: [Self.ordered])?.detail?.contains("writes DESC") == true)
    }

    @Test("Against a server known to keep keys ascending, the script writes them so and keeps the rest")
    func olderServerGetsAscendingKeys() {
        for rules in [Self.rules(Self.current, Self.older), Self.rules(Self.older, Self.current)] {
            let written = rules.written(Self.ordered).indexes.first?.toPlugin()
            #expect(written?.ddlMethodAndKeys == "(`a`, `b`) USING BTREE COMMENT 'by b' INVISIBLE")
            #expect(written?.descendingColumns == nil)
            #expect(rules.notice(for: [Self.ordered])?.detail?.contains("ascending") == true)
        }
    }
}
