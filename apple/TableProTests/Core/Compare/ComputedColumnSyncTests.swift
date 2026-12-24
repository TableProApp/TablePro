//
//  ComputedColumnSyncTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class ColumnDDLDriver: PluginDriverStub, @unchecked Sendable {
    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String? {
        "ADD \(column.name)"
    }

    func generateModifyColumnSQL(
        table: String, oldColumn: PluginColumnDefinition, newColumn: PluginColumnDefinition
    ) -> String? {
        "MODIFY \(oldColumn.name) \(newColumn.name)"
    }

    func generateDropColumnSQL(table: String, columnName: String) -> String? {
        "DROP \(columnName)"
    }
}

struct ComputedColumnSyncTests {
    private static func info(
        _ name: String, _ dataType: String = "String", kind: GenerationKind? = nil, expression: String? = nil,
        defaultValue: String? = nil
    ) -> PluginColumnInfo {
        PluginColumnInfo(
            name: name, dataType: dataType, isNullable: false, defaultValue: defaultValue,
            isGenerated: kind == .stored || kind == .virtual,
            generationExpression: expression, generationKind: kind
        )
    }

    private static func read(_ columns: [PluginColumnInfo]) -> TableStructureRead {
        TableStructureRead(
            table: PluginTableInfo(name: "events", type: "TABLE", schema: nil, comment: nil),
            columns: columns, indexes: [], foreignKeys: [], metadata: nil, failure: nil
        )
    }

    private static func snapshot(_ columns: [PluginColumnInfo]) throws -> TableStructureSnapshot {
        try #require(read(columns).snapshot)
    }

    private func script(source: [PluginColumnInfo], target: [PluginColumnInfo]) throws -> [String] {
        let changes = StructureDiffEngine()
            .compareTable(source: try Self.snapshot(source), target: try Self.snapshot(target)).changes
        return try SchemaSyncScriptBuilder(
            targetDriver: ColumnDDLDriver(), targetDatabaseType: .clickhouse, targetSchema: nil
        )
        .changeStatements(on: "events", objectName: "events", changes: changes)
        .map { $0.sql.trimmingCharacters(in: CharacterSet(charactersIn: ";")) }
    }

    private func save(_ changes: [SchemaChange]) throws -> [String] {
        try SchemaStatementGenerator(tableName: "events", pluginDriver: ColumnDDLDriver())
            .generate(changes: changes)
            .map { $0.sql.trimmingCharacters(in: CharacterSet(charactersIn: ";")) }
    }

    private static func column(_ info: PluginColumnInfo) -> EditableColumnDefinition {
        EditableColumnDefinition.from(ColumnInfo(info))
    }

    // MARK: - Order

    @Test("A column is added before the columns whose expression names it")
    func addedColumnsFollowTheirExpressions() throws {
        #expect(try script(
            source: [
                Self.info("a"),
                Self.info("m", kind: .stored, expression: "upper(b)"),
                Self.info("d", defaultValue: "lower(`m`)"),
                Self.info("b"),
            ],
            target: [Self.info("a"), Self.info("d", defaultValue: "'x'")]
        ) == ["ADD b", "ADD m", "MODIFY d d"])
    }

    @Test("A column is dropped after the columns whose expression named it")
    func droppedColumnsWaitForTheirExpressions() throws {
        #expect(try script(
            source: [Self.info("m", kind: .stored, expression: "upper(b)"), Self.info("b")],
            target: [Self.info("m", kind: .stored, expression: "upper(a)"), Self.info("a")]
        ) == ["ADD b", "MODIFY m m", "DROP a"])
        #expect(try script(
            source: [Self.info("z")],
            target: [Self.info("z"), Self.info("a"), Self.info("m", kind: .virtual, expression: "upper(a)")]
        ) == ["DROP m", "DROP a"])
    }

    @Test("A save from the Structure tab is written in the same order")
    func structureSaveOrder() throws {
        let old = Self.column(Self.info("m", kind: .stored, expression: "upper(a)"))
        let new = Self.column(Self.info("m", kind: .stored, expression: "upper(b)"))
        #expect(try save([
            .deleteColumn(Self.column(Self.info("a"))),
            .modifyColumn(old: old, new: new),
            .addColumn(Self.column(Self.info("b"))),
        ]) == ["ADD b", "MODIFY m m", "DROP a"])
    }

    @Test("Without an expression between them, drops, edits and additions keep their order")
    func orderWithoutExpressions() throws {
        let a = Self.column(Self.info("a"))
        let b = Self.column(Self.info("b"))
        // `abc` is not `a`.
        let c = Self.column(Self.info("c", kind: .stored, expression: "upper(abc)"))
        #expect(try save([.addColumn(c), .modifyColumn(old: b, new: b), .deleteColumn(a)])
            == ["DROP a", "MODIFY b b", "ADD c"])
        #expect(try save([.addColumn(a), .deleteColumn(a)]) == ["DROP a", "ADD a"])
    }

    @Test("A name is taken only after the column that has it gives it up")
    func renameFreesTheName() throws {
        let a = Self.column(Self.info("a"))
        let b = Self.column(Self.info("b"))
        let c = Self.column(Self.info("c"))
        #expect(try save([.modifyColumn(old: a, new: b), .modifyColumn(old: b, new: c), .addColumn(a)])
            == ["MODIFY b c", "MODIFY a b", "ADD a"])
        #expect(try save([.modifyColumn(old: a, new: b), .modifyColumn(old: b, new: a)])
            == ["MODIFY a b", "MODIFY b a"])
    }

    // MARK: - Comparison

    @Test("Two columns computed by different expressions differ, and the definitions show it")
    func expressionIsCompared() throws {
        let source = try Self.snapshot([Self.info("m", kind: .stored, expression: "upper(a)")])
        let target = try Self.snapshot([Self.info("m", kind: .virtual, expression: "upper(a)")])
        #expect(StructureDiffEngine().compareTable(source: source, target: target).status == .differs)
        #expect(TableDefinitionRenderer.lines(for: source)[1]
            == "  COLUMN m String NOT NULL GENERATED ALWAYS AS (upper(a)) STORED")
        let ephemeral = try Self.snapshot([Self.info("e", kind: .ephemeral, expression: "'x'")])
        #expect(TableDefinitionRenderer.lines(for: ephemeral)[1] == "  COLUMN e String NOT NULL EPHEMERAL 'x'")
    }

    @Test("A column change that can lose values is held back")
    func storedValuesAreAHazard() {
        func isHeldBack(_ old: PluginColumnInfo, _ new: PluginColumnInfo) -> Bool {
            SyncSafetyClassifier()
                .hazards(for: .modifyColumn(old: Self.column(old), new: Self.column(new)), typeFamily: .clickhouse)
                .contains { $0.kind == .dataLoss && $0.severity == .refusedByDefault }
        }
        let plain = Self.info("m")
        let stored = Self.info("m", kind: .stored, expression: "upper(a)")
        let alias = Self.info("m", kind: .virtual, expression: "upper(a)")
        let ephemeral = Self.info("m", kind: .ephemeral)

        #expect(isHeldBack(plain, stored))
        #expect(isHeldBack(plain, alias))
        #expect(isHeldBack(stored, ephemeral))
        #expect(!isHeldBack(alias, stored))
        #expect(isHeldBack(alias, plain))
        #expect(isHeldBack(stored, plain))
        #expect(!isHeldBack(alias, Self.info("m", defaultValue: "upper(a)")))
        #expect(!isHeldBack(stored, Self.info("m", kind: .stored, expression: "lower(a)")))
    }

    /// SQL Server takes PERSISTED only on a deterministic formula, so the values stay what they were.
    @Test("A SQL Server column that stops being PERSISTED loses nothing, and one that becomes computed does")
    func sqlServerPersisted() {
        func isHeldBack(_ old: PluginColumnInfo, _ new: PluginColumnInfo) -> Bool {
            !SyncSafetyClassifier()
                .hazards(for: .modifyColumn(old: Self.column(old), new: Self.column(new)), typeFamily: .mssql)
                .isEmpty
        }
        let stored = Self.info("m", kind: .stored, expression: "[a]*[b]")
        let virtual = Self.info("m", kind: .virtual, expression: "[a]*[b]")
        #expect(!isHeldBack(stored, virtual))
        #expect(!isHeldBack(virtual, stored))
        #expect(isHeldBack(Self.info("m"), virtual))
    }

    // MARK: - An expression the login cannot read

    @Test("An expression that was not read is noted, and changes nothing by itself")
    func unreadExpressionIsNoted() throws {
        let unread = try Self.snapshot([Self.info("m", kind: .virtual)])
        let read = try Self.snapshot([Self.info("m", kind: .virtual, expression: "[a]*[b]")])
        for (source, target) in [(unread, read), (read, unread), (unread, unread)] {
            let result = StructureDiffEngine().compareTable(source: source, target: target)
            #expect(result.status == .differs)
            #expect(result.changes.isEmpty)
            #expect(result.notes.count == 1)
        }
        #expect(StructureDiffEngine().compareTable(source: read, target: read).status == .identical)
        #expect(TableDefinitionRenderer.lines(for: unread)[1] == "  COLUMN m String NOT NULL GENERATED ALWAYS VIRTUAL")

        let ordinary = try Self.snapshot([Self.info("m")])
        #expect(StructureDiffEngine().compareTable(source: unread, target: ordinary).changes.count == 1)
    }

    @Test("A computed column whose expression was not read is still neither read from nor written to")
    func unreadColumnIsNotWritten() throws {
        let columns = [Self.info("a"), Self.info("m", kind: .virtual)]
        #expect(try self.draft(source: columns).targetColumns == ["a"])
        let into = try self.draft(source: [Self.info("a"), Self.info("m")], target: columns)
        #expect(into.targetColumns == ["a"])
        #expect(into.columnChoices?.targetColumns == ["a"])

        let elsewhere = try self.draft(source: columns, to: .postgresql)
        #expect(elsewhere.targetStructure.columns.allSatisfy { !$0.isComputed })
        #expect(elsewhere.sourceColumns == ["a", "m"])
        #expect(elsewhere.conversionNotes.filter { $0.subject == "m" }.count == 1)
    }

    // MARK: - Reading

    @Test("A column that cannot be selected is left out of the columns a query names")
    func ephemeralIsNotSelected() {
        let entry = SchemaColumnStore.Entry(fetchedColumns: [
            ColumnInfo(Self.info("a")), ColumnInfo(Self.info("e", kind: .ephemeral)),
            ColumnInfo(Self.info("m", kind: .stored, expression: "upper(a)")),
        ])
        #expect(entry.columns == ["a", "m"])

        let matched = CompareRunner.targetColumns(
            matching: [Self.info("a"), Self.info("e", kind: .ephemeral), Self.info("f")],
            in: [Self.info("a"), Self.info("e"), Self.info("f", kind: .ephemeral)]
        )
        #expect(matched.keys.sorted() == ["a"])
    }

    // MARK: - Copy

    private func draft(
        source: [PluginColumnInfo], target: [PluginColumnInfo]? = nil, to databaseType: DatabaseType = .clickhouse
    ) throws -> ObjectCopyTableDraft {
        func endpoint(_ database: String, _ type: DatabaseType) -> DatabaseEndpoint {
            DatabaseEndpoint(
                scope: DatabaseScope(connectionId: UUID(), database: database, schema: nil),
                connectionName: database, databaseType: type, safeModeLevel: .silent, color: .blue
            )
        }
        let selection = ObjectCopySelection(kind: .table, name: "events", schema: nil)
        return ObjectCopyTableDraft(
            selection: selection,
            read: Self.read(source),
            snapshot: try Self.snapshot(source),
            targetSnapshot: try target.map(Self.snapshot),
            targetColumns: target ?? [],
            existsInTarget: target != nil,
            sourceSchema: nil,
            targetSchema: nil,
            targetServerVersion: nil,
            request: ObjectCopyRequest(
                source: endpoint("app", .clickhouse),
                destination: .existing(endpoint("staging", databaseType)),
                objects: [selection],
                content: target == nil ? .structureAndData : .data,
                existingPolicy: .appendData,
                errorHandling: .stopAndRollback,
                wrapEachTableInTransaction: true
            )
        )
    }

    private static let everyKind = [
        info("a"),
        info("m", kind: .stored, expression: "upper(a)"),
        info("l", kind: .virtual, expression: "upper(a)"),
        info("e", kind: .ephemeral, expression: "'x'"),
        info("f", kind: .ephemeral),
    ]

    @Test("A copied table keeps every column's kind, and only the ordinary columns are copied")
    func copyKeepsTheKind() throws {
        let draft = try self.draft(source: Self.everyKind)
        let written = draft.targetStructure.columns.map { $0.toPlugin() }
        #expect(written.map { $0.generationKind } == [nil, .stored, .virtual, .ephemeral, .ephemeral])
        #expect(written.map { $0.generationExpression } == [nil, "upper(a)", "upper(a)", "'x'", nil])
        #expect(draft.sourceColumns == ["a"])
        #expect(draft.targetColumns == ["a"])
    }

    /// `inserted_at DateTime MATERIALIZED now()` holds when its row was written, and the copy writes the row again.
    @Test("The plan says which values the target computes again")
    func recomputedValues() throws {
        #expect(try self.draft(source: Self.everyKind).note?.contains("computes m again") == true)
        #expect(try self.draft(source: [Self.info("a")], target: Self.everyKind).note != nil)
        #expect(try self.draft(source: [Self.info("a")]).note == nil)
        #expect(try self.draft(source: Self.everyKind, to: .postgresql).note == nil)
    }

    @Test("Rows added to a table fill its ephemeral columns, and skip the ones the server computes")
    func appendingFillsEphemeralColumns() throws {
        let draft = try self.draft(source: [Self.info("a"), Self.info("m"), Self.info("e")], target: Self.everyKind)
        #expect(draft.targetColumns == ["a", "e"])
        #expect(draft.columnChoices?.targetColumns == ["a", "e", "f"])
    }

    @Test("A column pasted into another kind of database keeps an expression only where it can be corrected")
    func pasteElsewhere() {
        let ephemeral = Self.column(Self.info("e", kind: .ephemeral, expression: "'x'"))
        let elsewhere = ephemeral.pasted(from: .clickhouse, into: .postgresql, showsExpression: true)
        #expect(elsewhere.generationKind == nil)
        #expect(elsewhere.generationExpression == nil)
        #expect(ephemeral.pasted(from: .clickhouse, into: .clickhouse, showsExpression: false).generationKind == .ephemeral)

        let stored = Self.column(Self.info("m", kind: .stored, expression: "json_unquote(a)"))
        #expect(stored.pasted(from: .mysql, into: .postgresql, showsExpression: true).generationKind == .stored)
        #expect(stored.pasted(from: .mysql, into: .clickhouse, showsExpression: false).generationExpression == nil)
    }

    @Test("Another kind of database gets the computed values, and no column for what was never stored")
    func anotherEngine() throws {
        let draft = try self.draft(source: Self.everyKind, to: .postgresql)
        #expect(draft.targetStructure.columns.map { $0.name } == ["a", "m", "l"])
        #expect(draft.targetStructure.columns.allSatisfy { $0.generationKind == nil })
        #expect(draft.sourceColumns == ["a", "m", "l"])
        #expect(draft.conversionNotes.filter { $0.subject == "e" || $0.subject == "f" }.count == 2)
    }
}
