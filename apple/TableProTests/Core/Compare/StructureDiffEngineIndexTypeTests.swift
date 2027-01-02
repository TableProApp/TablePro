//
//  StructureDiffEngineIndexTypeTests.swift
//  TableProTests
//
//  Compare & Sync over two indexes that differ only in their access method.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct StructureDiffEngineIndexTypeTests {
    private static let table = PluginTableInfo(name: "items", schema: "public", comment: nil)

    private static func snapshot(indexType: String) -> TableStructureSnapshot {
        TableStructureSnapshot.from(
            table: table,
            columns: [PluginColumnInfo(name: "a", dataType: "integer")],
            indexes: [PluginIndexInfo(name: "items_a", columns: ["a"], type: indexType)],
            foreignKeys: []
        )
    }

    /// Both used to be read as BTREE, so a bloom index on one side and a b-tree on the other compared
    /// as the same index and the sync script never rebuilt it.
    @Test("A bloom index and a b-tree over the same column are different indexes")
    func accessMethodIsADifference() {
        let result = StructureDiffEngine().compareTable(
            source: Self.snapshot(indexType: "bloom"),
            target: Self.snapshot(indexType: "btree")
        )
        #expect(result.changes.count == 2)
    }

    private static func snapshot(descending: [String]?, spelling: String? = nil) -> TableStructureSnapshot {
        TableStructureSnapshot.from(
            table: table,
            columns: [PluginColumnInfo(name: "a", dataType: "int"), PluginColumnInfo(name: "b", dataType: "int")],
            indexes: [PluginIndexInfo(
                name: "items_ab", columns: ["a", "b"], type: "NONCLUSTERED", expressions: nil, includedColumns: nil,
                ddlMethodAndKeys: spelling, ddlWhereClause: nil, isValid: nil, descendingColumns: descending, isConstraint: nil
            )],
            foreignKeys: []
        )
    }

    @Test("An index in descending order is another index, and the definition says which one")
    func keyOrderIsADifference() {
        let descending = Self.snapshot(descending: ["b"])
        let ascending = Self.snapshot(descending: nil)
        #expect(StructureDiffEngine().compareTable(source: descending, target: ascending).changes.count == 2)
        #expect(StructureDiffEngine().compareTable(source: descending, target: descending).changes.isEmpty)
        #expect(TableDefinitionRenderer.indexLines(for: descending.indexes)
            == ["INDEX items_ab (a, b DESC) USING NONCLUSTERED"])
    }

    @Test("Against a server that doesn't store DESC, the same key is the same index, and is written ascending")
    func droppedKeyOrderIsNoDifference() {
        let source = Self.snapshot(descending: ["b"], spelling: "(`a`, `b` DESC) USING BTREE")
        let target = Self.snapshot(descending: nil)
        #expect(source.hasDescendingKeys)
        #expect(!target.hasDescendingKeys)
        #expect(StructureDiffEngine().compareTable(source: source.droppingKeyOrder(), target: target).status == .identical)
        #expect(source.droppingKeyOrder().indexes.first?.toPlugin().ddlMethodAndKeys == "(`a`, `b`) USING BTREE")
        #expect(source.droppingKeyOrder().indexes.first?.toPlugin().descendingColumns == nil)
        #expect(target.droppingKeyOrder() == target)
        #expect(StructureDiffEngine().compareTable(source: target, target: source.droppingKeyOrder()).status == .identical)
    }

    private static func index(_ type: String, _ columns: [String], filter: String? = nil, name: String = "ix")
        -> EditableIndexDefinition {
        EditableIndexDefinition(
            id: UUID(), name: name, columns: columns, type: .init(rawValue: type), isUnique: false, isPrimary: false,
            comment: nil, whereClause: filter
        )
    }

    private static func changes(_ source: EditableIndexDefinition, _ target: EditableIndexDefinition) -> Int {
        StructureDiffEngine().indexChanges(source: [source], target: [target]).changes.count
    }

    @Test("A clustered columnstore index is the same whatever columns the table has, and no columnstore has an order")
    func columnstoreColumns() {
        let clustered = "CLUSTERED COLUMNSTORE", nonclustered = "NONCLUSTERED COLUMNSTORE"
        #expect(Self.changes(Self.index(clustered, ["a", "b"]), Self.index(clustered, ["a"])) == 0)
        #expect(Self.changes(Self.index(nonclustered, ["a", "b"]), Self.index(nonclustered, ["b", "a"])) == 0)
        #expect(Self.changes(Self.index(nonclustered, ["a", "b"]), Self.index(nonclustered, ["a"])) == 2)
        #expect(Self.changes(Self.index("NONCLUSTERED", ["a", "b"]), Self.index("NONCLUSTERED", ["b", "a"])) == 2)
    }

    @Test("An index whose filter one login can't read is left as it is, with the reason")
    func unreadFilterIsNotCompared() {
        let unread = String(localized: "Can't be read with this login")
        let read = Self.index("NONCLUSTERED", ["a"], filter: "([a]>(0))")
        let hidden = Self.index("NONCLUSTERED", ["a"], filter: unread)
        for (source, target) in [(read, hidden), (hidden, read)] {
            let outcome = StructureDiffEngine().indexChanges(source: [source], target: [target])
            #expect(outcome.changes.isEmpty)
            #expect(outcome.notes.count == 1)
            #expect(outcome.notes.first?.contains("ix") == true)
        }
        #expect(Self.changes(Self.index("NONCLUSTERED", ["a"]), hidden) == 2)
        #expect(Self.changes(read, Self.index("NONCLUSTERED", ["a"], filter: "([a]>(1))")) == 2)
    }

    @Test("Two indexes alike but for filters nobody can read pair by name")
    func unreadFiltersPairByName() {
        let unread = String(localized: "Can't be read with this login")
        let source = [Self.index("NONCLUSTERED", ["a"], filter: "x", name: "i1"), Self.index("NONCLUSTERED", ["a"], filter: "y", name: "i2")]
        let target = [Self.index("NONCLUSTERED", ["a"], filter: unread, name: "i2"), Self.index("NONCLUSTERED", ["a"], filter: unread, name: "i1")]
        let outcome = StructureDiffEngine().indexChanges(source: source, target: target)
        #expect(outcome.changes.isEmpty)
        #expect(outcome.notes.count == 2)
        let renamed = StructureDiffEngine().indexChanges(source: [source[0]], target: [target[0]])
        #expect(renamed.changes.map(\.isDelete) == [false])
        #expect(renamed.notes.count == 1)
        #expect(renamed.notes.first?.contains("i2") == true)
    }

    @Test("An index whose filter the source can't read is never written, and nothing that may be it is dropped")
    func unreadSourceFilterIsNotWritten() {
        let unread = String(localized: "Can't be read with this login")
        let source = Self.index("NONCLUSTERED", ["a"], filter: unread, name: "i1")
        for target in [
            Self.index("NONCLUSTERED", ["a"], filter: "([a]>(0))", name: "i2"),
            Self.index("NONCLUSTERED", ["b"], filter: "([a]>(0))", name: "i1")
        ] {
            let outcome = StructureDiffEngine().indexChanges(source: [source], target: [target])
            #expect(outcome.changes.isEmpty)
            #expect(outcome.notes.count == 2)
            #expect(outcome.notes.contains { $0.contains(target.name) && $0.contains("dropped") })
            #expect(source.notCreatedNote.map(outcome.notes.contains) == true)
        }
        let other = Self.index("NONCLUSTERED", ["b"], name: "i3")
        let apart = StructureDiffEngine().indexChanges(source: [source], target: [other])
        #expect(apart.changes.map(\.isDelete) == [true])
        #expect(apart.notes.count == 1)
    }

    @Test("An index isn't added under a name the target keeps")
    func takenNameIsNotAdded() {
        let unread = String(localized: "Can't be read with this login")
        let needed = Self.index("NONCLUSTERED", ["b"], name: "I2")
        let hidden = StructureDiffEngine().indexChanges(
            source: [Self.index("NONCLUSTERED", ["a"], filter: unread, name: "i1"), needed],
            target: [Self.index("NONCLUSTERED", ["a"], filter: "([a]>(0))", name: "i2")]
        )
        #expect(hidden.changes.isEmpty)
        #expect(hidden.notes.count == 3)
        #expect(hidden.notes.last?.contains("I2") == true)

        let paired = StructureDiffEngine().indexChanges(
            source: [Self.index("NONCLUSTERED", ["a"], name: "i1"), needed],
            target: [Self.index("NONCLUSTERED", ["a"], name: "i2")]
        )
        #expect(paired.changes.isEmpty)
        #expect(paired.notes.count == 2)
    }

    @Test("With identifier case compared, a name that differs only in case still counts as taken")
    func takenNameIgnoresCase() {
        var options = StructureCompareOptions.default
        options.ignoreIdentifierCase = false
        let unread = String(localized: "Can't be read with this login")
        let hidden = Self.index("NONCLUSTERED", ["a"], filter: unread, name: "I1")

        let taken = StructureDiffEngine(options: options).indexChanges(
            source: [hidden, Self.index("NONCLUSTERED", ["b"], name: "I2")],
            target: [Self.index("NONCLUSTERED", ["a"], filter: "([a]>(0))", name: "i2")]
        )
        #expect(taken.changes.isEmpty)
        #expect(taken.notes.count == 3)

        let replaced = StructureDiffEngine(options: options).indexChanges(
            source: [hidden], target: [Self.index("NONCLUSTERED", ["b"], name: "i1")]
        )
        #expect(replaced.changes.isEmpty)
        #expect(replaced.notes.count == 2)
    }

    @Test("A table only the source has names the index it's created without")
    func newTableNamesTheIndexLeftOut() {
        let snapshot = TableStructureSnapshot.from(
            table: Self.table,
            columns: [PluginColumnInfo(name: "a", dataType: "int")],
            indexes: [
                PluginIndexInfo(name: "i1", columns: ["a"], whereClause: String(localized: "Can't be read with this login")),
                PluginIndexInfo(name: "i2", columns: ["a"], whereClause: "([a]>(0))")
            ],
            foreignKeys: []
        )
        let result = StructureDiffEngine().compare(source: [snapshot], target: []).results.first
        #expect(result?.status == .onlyInSource)
        #expect(result?.suggestedAction == .create)
        #expect(result?.notes == snapshot.indexes.compactMap(\.notCreatedNote))
        #expect(result?.notes.count == 1)
    }

    @Test("An index pairs with the one of its name before another takes it")
    func namesPairFirst() {
        let source = [Self.index("BTREE", ["a"], name: "i1"), Self.index("BTREE", ["a"], name: "i2")]
        let outcome = StructureDiffEngine().indexChanges(source: source, target: [Self.index("BTREE", ["a"], name: "i2")])
        #expect(outcome.notes.isEmpty)
        #expect(outcome.changes.count == 1)
        guard case .addIndex(let added)? = outcome.changes.first else {
            Issue.record("i1 isn't added")
            return
        }
        #expect(added.name == "i1")
    }

    @Test("Where NULL goes is a difference too, read from PostgreSQL's own text whatever schema it names")
    func nullsOrderIsADifference() {
        let last = Self.snapshot(descending: ["b"], spelling: "USING btree (a public.int4_ops, b DESC NULLS LAST)")
        let plain = Self.snapshot(descending: ["b"], spelling: "USING btree (a dst.int4_ops, b DESC) WITH (fillfactor='70')")
        let lastElsewhere = Self.snapshot(descending: ["b"], spelling: "USING btree (a, b DESC NULLS LAST)")
        let unread = Self.snapshot(descending: ["b"])
        func changes(_ source: TableStructureSnapshot, _ target: TableStructureSnapshot) -> Int {
            StructureDiffEngine().compareTable(source: source, target: target).changes.count
        }
        #expect(changes(last, plain) == 2)
        #expect(changes(last, lastElsewhere) == 0)
        #expect(changes(last, unread) == 0)
        let uncut = Self.snapshot(descending: ["b"], spelling: "USING btree (a, b DESC NULLS LAST, c)")
        #expect(uncut.indexes.first?.keyNullsOrder == nil)
        #expect(changes(last, uncut) == 0)
        #expect(TableDefinitionRenderer.indexLines(for: last.indexes)
            == ["INDEX items_ab (a, b DESC NULLS LAST) USING NONCLUSTERED"])
    }

    @Test("The same access method spelled in two cases is the same index")
    func caseIsNotADifference() {
        let result = StructureDiffEngine().compareTable(
            source: Self.snapshot(indexType: "spgist"),
            target: Self.snapshot(indexType: "SPGIST")
        )
        #expect(result.changes.isEmpty)
    }
}
