//
//  SchemaStatementGeneratorPluginTests.swift
//  TableProTests
//
//  Tests for plugin-delegated DDL generation in SchemaStatementGenerator.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

/// Mock plugin driver that returns custom DDL for specific operations.
/// Methods return nil by default (operation skipped), unless overridden via closures.
private final class MockPluginDriver: PluginDriverStub, @unchecked Sendable {
    var addColumnHandler: ((String, PluginColumnDefinition) -> String?)?
    var modifyColumnHandler: ((String, PluginColumnDefinition, PluginColumnDefinition) -> String?)?
    var addColumnStatements: [String]?
    var modifyColumnStatements: [String]?
    var dropColumnHandler: ((String, String) -> String?)?
    var addIndexHandler: ((String, PluginIndexDefinition) -> String?)?
    var dropIndexHandler: ((String, String) -> String?)?
    var dropReadIndexHandler: ((PluginIndexDefinition) -> String?)?
    var modifyIndexHandler: ((String, String, PluginIndexDefinition) -> String?)?
    var addForeignKeyHandler: ((String, PluginForeignKeyDefinition) -> String?)?
    var dropForeignKeyHandler: ((String, String) -> String?)?
    var modifyPrimaryKeyHandler: ((String, [String], [String]) -> [String]?)?

    // MARK: - DDL Schema Generation

    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String? {
        addColumnHandler?(table, column)
    }

    func generateModifyColumnSQL(table: String, oldColumn: PluginColumnDefinition, newColumn: PluginColumnDefinition) -> String? {
        modifyColumnHandler?(table, oldColumn, newColumn)
    }

    func generateAddColumnStatements(table: String, schema: String?, column: PluginColumnDefinition) -> [String]? {
        addColumnStatements ?? generateAddColumnSQL(table: table, column: column).map { [$0] }
    }

    func generateModifyColumnStatements(
        table: String, schema: String?, oldColumn: PluginColumnDefinition, newColumn: PluginColumnDefinition
    ) -> [String]? {
        modifyColumnStatements
            ?? generateModifyColumnSQL(table: table, oldColumn: oldColumn, newColumn: newColumn).map { [$0] }
    }

    func generateDropColumnSQL(table: String, columnName: String) -> String? {
        dropColumnHandler?(table, columnName)
    }

    func generateAddIndexSQL(table: String, index: PluginIndexDefinition) -> String? {
        addIndexHandler?(table, index)
    }

    func generateDropIndexSQL(table: String, indexName: String) -> String? {
        dropIndexHandler?(table, indexName)
    }

    func generateDropIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String? {
        dropReadIndexHandler?(index) ?? generateDropIndexSQL(table: table, schema: schema, indexName: index.name)
    }

    func generateModifyIndexSQL(table: String, oldIndexName: String, newIndex: PluginIndexDefinition) -> String? {
        modifyIndexHandler?(table, oldIndexName, newIndex)
    }

    func generateAddForeignKeySQL(table: String, fk: PluginForeignKeyDefinition) -> String? {
        addForeignKeyHandler?(table, fk)
    }

    func generateDropForeignKeySQL(table: String, constraintName: String) -> String? {
        dropForeignKeyHandler?(table, constraintName)
    }

    func generateModifyPrimaryKeySQL(table: String, oldColumns: [String], newColumns: [String], constraintName: String?) -> [String]? {
        modifyPrimaryKeyHandler?(table, oldColumns, newColumns)
    }

    // MARK: - Required Protocol Stubs

    func ping() async throws {}
    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }
}

struct SchemaStatementGeneratorPluginTests {
    // MARK: - Helpers

    private func makeColumn(
        name: String = "email",
        dataType: String = "VARCHAR(255)",
        isNullable: Bool = true,
        isPrimaryKey: Bool = false,
        defaultValue: String? = nil
    ) -> EditableColumnDefinition {
        EditableColumnDefinition(
            id: UUID(),
            name: name,
            dataType: dataType,
            isNullable: isNullable,
            defaultValue: defaultValue,
            autoIncrement: false,
            unsigned: false,
            comment: nil,
            collation: nil,
            onUpdate: nil,
            charset: nil,
            extra: nil,
            isPrimaryKey: isPrimaryKey
        )
    }

    private func makeIndex(
        name: String = "idx_email",
        columns: [String] = ["email"],
        isUnique: Bool = false
    ) -> EditableIndexDefinition {
        EditableIndexDefinition(
            id: UUID(),
            name: name,
            columns: columns,
            type: .btree,
            isUnique: isUnique,
            isPrimary: false,
            comment: nil
        )
    }

    private func makeForeignKey(
        name: String = "fk_user_role",
        columns: [String] = ["role_id"],
        refTable: String = "roles",
        refColumns: [String] = ["id"]
    ) -> EditableForeignKeyDefinition {
        EditableForeignKeyDefinition(
            id: UUID(),
            name: name,
            columns: columns,
            referencedTable: refTable,
            referencedColumns: refColumns,
            onDelete: .cascade,
            onUpdate: .noAction
        )
    }

    // MARK: - Statements per request

    @Test("Each statement a driver writes for a column goes out on its own")
    func columnStatementsStaySeparate() throws {
        let mock = MockPluginDriver()
        mock.addColumnStatements = ["ADD a", "COMMENT a"]
        mock.modifyColumnStatements = ["RENAME a", "ADD b NULL"]
        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)

        let added = try generator.generate(changes: [.addColumn(makeColumn(name: "a"))])
        #expect(added.map(\.sql) == ["ADD a;", "COMMENT a;"])
        let modified = try generator.generate(changes: [
            .modifyColumn(old: makeColumn(name: "a"), new: makeColumn(name: "b"))
        ])
        #expect(modified.map(\.sql) == ["RENAME a;", "ADD b NULL;"])
        #expect(Set(modified.map(\.description)).count == 1)
    }

    // MARK: - Nil Return Tests (plugin returns nil -> throws error)

    @Test("Add column throws when plugin returns nil")
    func addColumnThrowsWhenNil() throws {
        let mock = MockPluginDriver()
        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let column = makeColumn()

        #expect(throws: (any Error).self) {
            _ = try generator.generate(changes: [.addColumn(column)])
        }
    }

    @Test("Drop column throws when plugin returns nil")
    func dropColumnThrowsWhenNil() throws {
        let mock = MockPluginDriver()
        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let column = makeColumn()

        #expect(throws: (any Error).self) {
            _ = try generator.generate(changes: [.deleteColumn(column)])
        }
    }

    @Test("Add index throws when plugin returns nil")
    func addIndexThrowsWhenNil() throws {
        let mock = MockPluginDriver()
        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let index = makeIndex()

        #expect(throws: (any Error).self) {
            _ = try generator.generate(changes: [.addIndex(index)])
        }
    }

    // MARK: - Plugin Override Tests

    @Test("Add column uses plugin SQL when provided")
    func addColumnPluginOverride() throws {
        let mock = MockPluginDriver()
        mock.addColumnHandler = { table, col in
            "ALTER TABLE \(table) ADD \(col.name) \(col.dataType) CUSTOM_SYNTAX"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let column = makeColumn()
        let stmts = try generator.generate(changes: [.addColumn(column)])

        #expect(stmts.count == 1)
        #expect(stmts[0].sql.contains("CUSTOM_SYNTAX"))
    }

    @Test("Modify column uses plugin SQL when provided")
    func modifyColumnPluginOverride() throws {
        let mock = MockPluginDriver()
        mock.modifyColumnHandler = { _, oldCol, newCol in
            "ALTER TABLE users CHANGE \(oldCol.name) TO \(newCol.name) PLUGIN_MODIFY"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let oldCol = makeColumn(name: "email")
        let newCol = makeColumn(name: "email_address")
        let stmts = try generator.generate(changes: [.modifyColumn(old: oldCol, new: newCol)])

        #expect(stmts.count == 1)
        #expect(stmts[0].sql.contains("PLUGIN_MODIFY"))
    }

    @Test("Drop column uses plugin SQL when provided")
    func dropColumnPluginOverride() throws {
        let mock = MockPluginDriver()
        mock.dropColumnHandler = { table, colName in
            "ALTER TABLE \(table) DROP \(colName) IF EXISTS"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let column = makeColumn()
        let stmts = try generator.generate(changes: [.deleteColumn(column)])

        #expect(stmts.count == 1)
        #expect(stmts[0].sql.contains("IF EXISTS"))
    }

    @Test("Add index uses plugin SQL when provided")
    func addIndexPluginOverride() throws {
        let mock = MockPluginDriver()
        mock.addIndexHandler = { table, idx in
            "CREATE INDEX \(idx.name) ON \(table) PLUGIN_INDEX"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let index = makeIndex()
        let stmts = try generator.generate(changes: [.addIndex(index)])

        #expect(stmts.count == 1)
        #expect(stmts[0].sql.contains("PLUGIN_INDEX"))
    }

    @Test("Drop index uses plugin SQL when provided")
    func dropIndexPluginOverride() throws {
        let mock = MockPluginDriver()
        mock.dropIndexHandler = { _, indexName in
            "DROP INDEX IF EXISTS \(indexName)"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let index = makeIndex()
        let stmts = try generator.generate(changes: [.deleteIndex(index)])

        #expect(stmts.count == 1)
        #expect(stmts[0].sql.contains("IF EXISTS"))
    }

    @Test("A dropped index reaches the driver with its constraint and directions, and keeps them when it is rebuilt")
    func dropIndexKeepsWhatWasRead() throws {
        let mock = MockPluginDriver()
        mock.dropReadIndexHandler = { index in
            "DROP \(index.isConstraint) \(index.schema ?? "").\(index.name)"
        }
        mock.addIndexHandler = { _, index in "ADD \(index.name) \(index.descendingColumns ?? []) \(index.isConstraint)" }
        let read = PluginIndexInfo(
            name: "UQ_A", columns: ["PRICE", "MADE"], isUnique: true, expressions: nil, includedColumns: nil,
            ddlMethodAndKeys: nil, ddlWhereClause: nil, isValid: nil, descendingColumns: ["MADE"], isConstraint: true,
            schema: "OTHER"
        )
        let decoded = try JSONDecoder().decode(PluginIndexInfo.self, from: JSONEncoder().encode(read))
        let index = EditableIndexDefinition.from(IndexInfo(decoded))
        var renamed = index
        renamed.name = "UQ_B"

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        #expect(try generator.generate(changes: [.deleteIndex(index)]).map(\.sql) == ["DROP true OTHER.UQ_A;"])
        #expect(try generator.generate(changes: [.modifyIndex(old: index, new: renamed)]).map(\.sql) == [
            "DROP true OTHER.UQ_A;", "ADD UQ_B [\"MADE\"] true;",
        ])
    }

    @Test("A constraint on an index that isn't unique is still dropped as a constraint, and never by its index's name")
    func dropUnvalidatedConstraint() throws {
        let mock = MockPluginDriver()
        mock.dropReadIndexHandler = { index in
            index.isConstraint ? "DROP CONSTRAINT \(index.name)" : "DROP INDEX \(index.name)"
        }
        mock.addIndexHandler = { _, index in "ADD \(index.name) \(index.isConstraint)" }
        let read = EditableIndexDefinition(
            id: UUID(), name: "UQ_A", columns: ["X"], type: .btree, isUnique: false, isPrimary: false, comment: nil,
            isConstraint: true
        )
        var edited = read
        edited.columns = ["Y"]

        let generator = SchemaStatementGenerator(tableName: "A", pluginDriver: mock)
        #expect(try generator.generate(changes: [.deleteIndex(read)]).map(\.sql) == ["DROP CONSTRAINT UQ_A;"])
        #expect(try generator.generate(changes: [.modifyIndex(old: read, new: edited)]).map(\.sql) == [
            "DROP CONSTRAINT UQ_A;", "ADD UQ_A false;",
        ])
    }

    @Test("Add foreign key uses plugin SQL when provided")
    func addForeignKeyPluginOverride() throws {
        let mock = MockPluginDriver()
        mock.addForeignKeyHandler = { table, fk in
            "ALTER TABLE \(table) ADD FK \(fk.name) PLUGIN_FK"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let fk = makeForeignKey()
        let stmts = try generator.generate(changes: [.addForeignKey(fk)])

        #expect(stmts.count == 1)
        #expect(stmts[0].sql.contains("PLUGIN_FK"))
    }

    @Test("Drop foreign key uses plugin SQL when provided")
    func dropForeignKeyPluginOverride() throws {
        let mock = MockPluginDriver()
        mock.dropForeignKeyHandler = { _, constraintName in
            "ALTER TABLE users DROP CONSTRAINT \(constraintName) PLUGIN_DROP_FK"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let fk = makeForeignKey()
        let stmts = try generator.generate(changes: [.deleteForeignKey(fk)])

        #expect(stmts.count == 1)
        #expect(stmts[0].sql.contains("PLUGIN_DROP_FK"))
    }

    @Test("Modify primary key uses plugin SQL when provided")
    func modifyPrimaryKeyPluginOverride() throws {
        let mock = MockPluginDriver()
        mock.modifyPrimaryKeyHandler = { table, _, newCols in
            [
                "ALTER TABLE \(table) DROP PRIMARY KEY",
                "ALTER TABLE \(table) ADD PRIMARY KEY (\(newCols.joined(separator: ", "))) PLUGIN_PK"
            ]
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let stmts = try generator.generate(changes: [.modifyPrimaryKey(old: ["id"], new: ["id", "tenant_id"])])

        #expect(stmts.count == 2)
        #expect(stmts[1].sql.contains("PLUGIN_PK"))
        #expect(stmts[0].isDestructive)
    }

    // MARK: - Mixed Override/Nil

    @Test("Mixed operations: throws when any plugin returns nil")
    func mixedPluginAndNil() throws {
        let mock = MockPluginDriver()
        mock.addColumnHandler = { _, col in
            "PLUGIN_ADD_COL \(col.name)"
        }
        // dropColumnHandler is nil, so drop throws

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)

        let addCol = makeColumn(name: "age", dataType: "INT")
        let dropCol = makeColumn(name: "old_field")

        #expect(throws: (any Error).self) {
            _ = try generator.generate(changes: [
                .addColumn(addCol),
                .deleteColumn(dropCol)
            ])
        }
    }

    // MARK: - Modify Index/FK (drop+recreate via plugin)

    @Test("Modify index generates drop and create via plugin")
    func modifyIndexViaPlugin() throws {
        let mock = MockPluginDriver()
        mock.dropIndexHandler = { _, indexName in
            "DROP INDEX \(indexName)"
        }
        mock.addIndexHandler = { table, idx in
            "CREATE INDEX \(idx.name) ON \(table) (\(idx.columns.joined(separator: ", ")))"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let oldIndex = makeIndex(name: "idx_email", columns: ["email"])
        let newIndex = makeIndex(name: "idx_email", columns: ["email", "name"], isUnique: true)
        let stmts = try generator.generate(changes: [.modifyIndex(old: oldIndex, new: newIndex)])

        #expect(stmts.count == 2)
        #expect(stmts[0].sql.contains("DROP INDEX"))
        #expect(stmts[1].sql.contains("CREATE INDEX"))
    }

    @Test("Modify index throws when drop returns nil")
    func modifyIndexThrowsWhenDropNil() throws {
        let mock = MockPluginDriver()
        mock.addIndexHandler = { table, idx in
            "CREATE INDEX \(idx.name) ON \(table)"
        }
        // dropIndexHandler is nil

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let oldIndex = makeIndex(name: "idx_email")
        let newIndex = makeIndex(name: "idx_email", columns: ["email", "name"])

        #expect(throws: (any Error).self) {
            _ = try generator.generate(changes: [.modifyIndex(old: oldIndex, new: newIndex)])
        }
    }

    @Test("A modified index the driver replaces in one statement is written as that one statement")
    func modifyIndexInOneStatement() throws {
        let mock = MockPluginDriver()
        mock.dropIndexHandler = { _, name in "DROP INDEX \(name)" }
        mock.addIndexHandler = { table, idx in "CREATE INDEX \(idx.name) ON \(table)" }
        mock.modifyIndexHandler = { table, oldName, idx in
            "ALTER TABLE \(table) DROP INDEX \(oldName), ADD INDEX \(idx.name)"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let stmts = try generator.generate(changes: [
            .modifyIndex(old: makeIndex(name: "idx_email"), new: makeIndex(name: "idx_email_name")),
            .addIndex(makeIndex(name: "idx_other"))
        ])

        let sql = stmts.map { $0.sql }
        #expect(sql == [
            "ALTER TABLE users DROP INDEX idx_email, ADD INDEX idx_email_name;",
            "CREATE INDEX idx_other ON users;"
        ])
    }

    @Test("A modified index is split around column changes even when the driver can replace it whole")
    func modifyIndexSplitsAroundColumnWork() throws {
        let mock = MockPluginDriver()
        mock.addColumnHandler = { table, col in "ALTER TABLE \(table) ADD COLUMN \(col.name)" }
        mock.dropIndexHandler = { _, name in "DROP INDEX \(name)" }
        mock.addIndexHandler = { table, idx in "CREATE INDEX \(idx.name) ON \(table)" }
        mock.modifyIndexHandler = { table, oldName, _ in "ALTER TABLE \(table) REPLACE \(oldName)" }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let stmts = try generator.generate(changes: [
            .modifyIndex(old: makeIndex(name: "idx_name"), new: makeIndex(name: "idx_name", columns: ["name", "email"])),
            .addColumn(makeColumn(name: "email"))
        ])

        let sql = stmts.map { $0.sql }
        #expect(sql == [
            "DROP INDEX idx_name;",
            "ALTER TABLE users ADD COLUMN email;",
            "CREATE INDEX idx_name ON users;"
        ])
    }

    // MARK: - An index deleted and added back under its name

    private func replacingDriver(canReplaceInOneStatement: Bool) -> MockPluginDriver {
        let mock = MockPluginDriver()
        mock.addColumnHandler = { table, col in "ALTER TABLE \(table) ADD COLUMN \(col.name)" }
        mock.dropIndexHandler = { _, name in "DROP INDEX \(name)" }
        mock.addIndexHandler = { table, idx in "CREATE INDEX \(idx.name) ON \(table) (\(idx.columns.joined(separator: ", ")))" }
        if canReplaceInOneStatement {
            mock.modifyIndexHandler = { table, oldName, idx in
                "ALTER TABLE \(table) DROP INDEX \(oldName), ADD INDEX \(idx.name) (\(idx.columns.joined(separator: ", ")))"
            }
        }
        return mock
    }

    /// Measured on MariaDB 13.0.2: `DROP INDEX idx_a, ADD UNIQUE INDEX idx_a (b)` over duplicate
    /// values fails with ERROR 1062 and keeps `idx_a`, where the two statements on their own drop it
    /// and then fail.
    @Test("An index deleted and added back under its name is replaced in one statement where the driver has one")
    func sameNameDropAndAddIsOneReplacement() throws {
        let stmts = try SchemaStatementGenerator(tableName: "users", pluginDriver: replacingDriver(canReplaceInOneStatement: true))
            .generate(changes: [
                .addIndex(makeIndex(name: "idx_a", columns: ["title"])),
                .deleteIndex(makeIndex(name: "idx_a", columns: ["body"]))
            ])

        #expect(stmts.map(\.sql) == ["ALTER TABLE users DROP INDEX idx_a, ADD INDEX idx_a (title);"])
    }

    @Test("An index deleted and added back under its name is dropped before it is added where the driver cannot replace it")
    func sameNameDropAndAddDropsFirst() throws {
        let stmts = try SchemaStatementGenerator(tableName: "users", pluginDriver: replacingDriver(canReplaceInOneStatement: false))
            .generate(changes: [
                .addIndex(makeIndex(name: "idx_a", columns: ["title"])),
                .deleteIndex(makeIndex(name: "idx_a", columns: ["body"]))
            ])

        #expect(stmts.map(\.sql) == ["DROP INDEX idx_a;", "CREATE INDEX idx_a ON users (title);"])
    }

    @Test("An index deleted and added back under its name is split around a column the same save adds")
    func sameNameDropAndAddSplitsAroundColumnWork() throws {
        let stmts = try SchemaStatementGenerator(tableName: "users", pluginDriver: replacingDriver(canReplaceInOneStatement: true))
            .generate(changes: [
                .addIndex(makeIndex(name: "idx_a", columns: ["title"])),
                .addColumn(makeColumn(name: "title")),
                .deleteIndex(makeIndex(name: "idx_a", columns: ["body"]))
            ])

        #expect(stmts.map(\.sql) == [
            "DROP INDEX idx_a;",
            "ALTER TABLE users ADD COLUMN title;",
            "CREATE INDEX idx_a ON users (title);"
        ])
    }

    @Test("A deleted index's name is free before another index is renamed onto it")
    func deletedNameIsDroppedBeforeARenameTakesIt() throws {
        let stmts = try SchemaStatementGenerator(tableName: "users", pluginDriver: replacingDriver(canReplaceInOneStatement: true))
            .generate(changes: [
                .modifyIndex(old: makeIndex(name: "idx_b", columns: ["title"]), new: makeIndex(name: "idx_a", columns: ["title"])),
                .deleteIndex(makeIndex(name: "idx_a", columns: ["body"]))
            ])

        #expect(stmts.map(\.sql) == [
            "DROP INDEX idx_a;",
            "ALTER TABLE users DROP INDEX idx_b, ADD INDEX idx_a (title);"
        ])
    }

    @Test("Indexes deleted and added under different names stay a drop and an add")
    func differentNamesAreNotPaired() throws {
        let stmts = try SchemaStatementGenerator(tableName: "users", pluginDriver: replacingDriver(canReplaceInOneStatement: true))
            .generate(changes: [
                .addIndex(makeIndex(name: "idx_b", columns: ["title"])),
                .deleteIndex(makeIndex(name: "idx_a", columns: ["body"]))
            ])

        #expect(stmts.map(\.sql) == ["DROP INDEX idx_a;", "CREATE INDEX idx_b ON users (title);"])
    }

    @Test("Each add under a deleted index's name takes one delete, and a second pass pairs nothing more")
    func pairingTakesOneDeletePerAdd() {
        let dropped = makeIndex(name: "idx_a", columns: ["body"])
        let replacement = makeIndex(name: "idx_a", columns: ["title"])
        let extra = makeIndex(name: "idx_a", columns: ["email"])
        let other = makeIndex(name: "idx_b", columns: ["body"])
        let staged: [SchemaChange] = [.deleteIndex(dropped), .addIndex(replacement), .addIndex(extra), .deleteIndex(other)]

        let paired = SchemaStatementGenerator.replacingIndexesInPlace(staged)
        #expect(paired == [.modifyIndex(old: dropped, new: replacement), .addIndex(extra), .deleteIndex(other)])
        #expect(SchemaStatementGenerator.replacingIndexesInPlace(paired) == paired)
    }

    // MARK: - Renames that pass names along

    private func renamed(_ name: String, to newName: String, on column: String) -> SchemaChange {
        .modifyIndex(old: makeIndex(name: name, columns: [column]), new: makeIndex(name: newName, columns: [column]))
    }

    /// Measured on MariaDB 13.0.2 with indexes `a`, `b` and `c`: in staging order, replacing `c` with
    /// `b` fails with ERROR 1061 while `b` still exists, and the save stops with `a` already dropped.
    @Test("A rename onto a name another rename frees runs after that rename")
    func renameChainRunsInNameOrder() throws {
        let stmts = try SchemaStatementGenerator(tableName: "users", pluginDriver: replacingDriver(canReplaceInOneStatement: true))
            .generate(changes: [
                renamed("c", to: "b", on: "z"),
                .deleteIndex(makeIndex(name: "a", columns: ["x"])),
                renamed("b", to: "a", on: "y")
            ])

        #expect(stmts.map(\.sql) == [
            "DROP INDEX a;",
            "ALTER TABLE users DROP INDEX b, ADD INDEX a (y);",
            "ALTER TABLE users DROP INDEX c, ADD INDEX b (z);"
        ])
    }

    @Test("An index added under a name a rename frees is added after that rename")
    func addWaitsForTheRenameThatFreesItsName() throws {
        let stmts = try SchemaStatementGenerator(tableName: "users", pluginDriver: replacingDriver(canReplaceInOneStatement: true))
            .generate(changes: [
                .addIndex(makeIndex(name: "a", columns: ["x"])),
                renamed("a", to: "c", on: "y")
            ])

        #expect(stmts.map(\.sql) == [
            "ALTER TABLE users DROP INDEX a, ADD INDEX c (y);",
            "CREATE INDEX a ON users (x);"
        ])
    }

    /// Measured on MariaDB 13.0.2: `DROP INDEX a, ADD INDEX b (x)` fails with ERROR 1061 while `b`
    /// exists, whichever of the two goes first. Dropping both and then adding both works.
    @Test("Two indexes trading names are dropped and added back")
    func swappedNamesAreDroppedAndAddedBack() throws {
        let stmts = try SchemaStatementGenerator(tableName: "users", pluginDriver: replacingDriver(canReplaceInOneStatement: true))
            .generate(changes: [renamed("a", to: "b", on: "x"), renamed("b", to: "a", on: "y")])

        #expect(stmts.map(\.sql) == [
            "DROP INDEX a;",
            "DROP INDEX b;",
            "CREATE INDEX b ON users (x);",
            "CREATE INDEX a ON users (y);"
        ])
    }

    @Test("A three-way rotation of index names is dropped and added back, and a rename outside it keeps its place")
    func rotationIsSplitAndTheRestStaysWhole() throws {
        let stmts = try SchemaStatementGenerator(tableName: "users", pluginDriver: replacingDriver(canReplaceInOneStatement: true))
            .generate(changes: [
                renamed("a", to: "b", on: "x"),
                renamed("d", to: "e", on: "w"),
                renamed("b", to: "c", on: "y"),
                renamed("c", to: "a", on: "z")
            ])

        #expect(stmts.map(\.sql) == [
            "DROP INDEX a;",
            "DROP INDEX b;",
            "DROP INDEX c;",
            "ALTER TABLE users DROP INDEX d, ADD INDEX e (w);",
            "CREATE INDEX b ON users (x);",
            "CREATE INDEX c ON users (y);",
            "CREATE INDEX a ON users (z);"
        ])
    }

    @Test("Modify foreign key generates drop and create via plugin")
    func modifyForeignKeyViaPlugin() throws {
        let mock = MockPluginDriver()
        mock.dropForeignKeyHandler = { _, name in
            "ALTER TABLE users DROP CONSTRAINT \(name)"
        }
        mock.addForeignKeyHandler = { table, fk in
            "ALTER TABLE \(table) ADD CONSTRAINT \(fk.name) FOREIGN KEY"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let oldFK = makeForeignKey(name: "fk_role")
        let newFK = makeForeignKey(name: "fk_role", refColumns: ["role_id"])
        let stmts = try generator.generate(changes: [.modifyForeignKey(old: oldFK, new: newFK)])

        #expect(stmts.count == 2)
        #expect(stmts[0].sql.contains("DROP CONSTRAINT"))
        #expect(stmts[1].sql.contains("ADD CONSTRAINT"))
    }

    // MARK: - Dependency Ordering

    @Test("Dependency ordering: FK drops before column drops")
    func dependencyOrderingFKBeforeColumn() throws {
        let mock = MockPluginDriver()
        mock.dropColumnHandler = { table, colName in
            "ALTER TABLE \(table) DROP COLUMN \(colName)"
        }
        mock.dropForeignKeyHandler = { _, name in
            "ALTER TABLE users DROP FOREIGN KEY \(name)"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let column = makeColumn(name: "role_id")
        let fk = makeForeignKey(name: "fk_role", columns: ["role_id"])
        let stmts = try generator.generate(changes: [
            .deleteColumn(column),
            .deleteForeignKey(fk)
        ])

        #expect(stmts.count == 2)
        #expect(stmts[0].sql.contains("DROP FOREIGN KEY"))
        #expect(stmts[1].sql.contains("DROP COLUMN"))
    }

    /// A modified index is a drop and a re-add, and the two halves belong on opposite sides of the
    /// column work: the replacement may cover a column this same save adds. Keeping them contiguous
    /// put the `CREATE INDEX` before the `ADD COLUMN` and the whole save failed with "no such
    /// column". Only a modified check constraint was ever split; the index arm was not.
    @Test("A modified index is re-created after the columns it may cover are added")
    func modifiedIndexIsSplitAcrossColumnAdds() throws {
        let mock = MockPluginDriver()
        mock.addColumnHandler = { table, col in "ALTER TABLE \(table) ADD COLUMN \(col.name) \(col.dataType)" }
        mock.addIndexHandler = { table, idx in "CREATE INDEX \(idx.name) ON \(table)" }
        mock.dropIndexHandler = { _, name in "DROP INDEX \(name)" }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let stmts = try generator.generate(changes: [
            .modifyIndex(
                old: makeIndex(name: "idx_name", columns: ["name"]),
                new: makeIndex(name: "idx_name", columns: ["name", "email"])
            ),
            .addColumn(makeColumn(name: "email"))
        ])

        let dropIndex = try #require(stmts.firstIndex { $0.sql.contains("DROP INDEX") })
        let addColumn = try #require(stmts.firstIndex { $0.sql.contains("ADD COLUMN") })
        let createIndex = try #require(stmts.firstIndex { $0.sql.contains("CREATE INDEX") })
        #expect(dropIndex < addColumn)
        #expect(addColumn < createIndex)
    }

    /// Same shape, same reason: a replacement key may reference a column this save adds.
    @Test("A modified foreign key is re-added after the columns it may reference")
    func modifiedForeignKeyIsSplitAcrossColumnAdds() throws {
        let mock = MockPluginDriver()
        mock.addColumnHandler = { table, col in "ALTER TABLE \(table) ADD COLUMN \(col.name) \(col.dataType)" }
        mock.addForeignKeyHandler = { table, fk in "ALTER TABLE \(table) ADD CONSTRAINT \(fk.name) FOREIGN KEY" }
        mock.dropForeignKeyHandler = { _, name in "ALTER TABLE users DROP FOREIGN KEY \(name)" }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let stmts = try generator.generate(changes: [
            .modifyForeignKey(
                old: makeForeignKey(name: "fk_role", columns: ["role_id"]),
                new: makeForeignKey(name: "fk_role", columns: ["team_id"])
            ),
            .addColumn(makeColumn(name: "team_id"))
        ])

        let dropKey = try #require(stmts.firstIndex { $0.sql.contains("DROP FOREIGN KEY") })
        let addColumn = try #require(stmts.firstIndex { $0.sql.contains("ADD COLUMN") })
        let addKey = try #require(stmts.firstIndex { $0.sql.contains("ADD CONSTRAINT") })
        #expect(dropKey < addColumn)
        #expect(addColumn < addKey)
    }

    @Test("All statements end with semicolon")
    func allStatementsEndWithSemicolon() throws {
        let mock = MockPluginDriver()
        mock.addColumnHandler = { table, col in
            "ALTER TABLE \(table) ADD COLUMN \(col.name) \(col.dataType)"
        }
        mock.addIndexHandler = { table, idx in
            "CREATE INDEX \(idx.name) ON \(table)"
        }
        mock.addForeignKeyHandler = { table, fk in
            "ALTER TABLE \(table) ADD CONSTRAINT \(fk.name) FOREIGN KEY"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let column = makeColumn(name: "field1")
        let index = makeIndex(name: "idx_field1", columns: ["field1"])
        let fk = makeForeignKey(name: "fk_field1", columns: ["field1"], refTable: "other", refColumns: ["id"])

        let stmts = try generator.generate(changes: [
            .addColumn(column),
            .addIndex(index),
            .addForeignKey(fk)
        ])

        for stmt in stmts {
            #expect(stmt.sql.hasSuffix(";"))
        }
    }

    @Test("Modify column with type change is destructive")
    func modifyColumnTypeChangeDestructive() throws {
        let mock = MockPluginDriver()
        mock.modifyColumnHandler = { _, _, newCol in
            "ALTER TABLE users MODIFY COLUMN \(newCol.name) \(newCol.dataType)"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let oldCol = makeColumn(name: "count", dataType: "INT")
        let newCol = makeColumn(name: "count", dataType: "BIGINT")
        let stmts = try generator.generate(changes: [.modifyColumn(old: oldCol, new: newCol)])

        #expect(stmts.count == 1)
        #expect(stmts[0].isDestructive == true)
    }

    /// `MODIFY COLUMN .. NOT NULL` reads as a plain write, so the execution gate only confirms it at
    /// Silent because the statement says it can refuse existing rows.
    @Test("Making a column NOT NULL is destructive with its type unchanged")
    func notNullWithSameTypeIsDestructive() throws {
        let mock = MockPluginDriver()
        mock.modifyColumnHandler = { _, _, newCol in
            "ALTER TABLE users MODIFY COLUMN \(newCol.name) \(newCol.dataType) NOT NULL"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let oldCol = makeColumn(name: "email", dataType: "VARCHAR(255)", isNullable: true)
        let newCol = makeColumn(name: "email", dataType: "VARCHAR(255)", isNullable: false)
        let stmts = try generator.generate(changes: [.modifyColumn(old: oldCol, new: newCol)])

        #expect(stmts.count == 1)
        #expect(stmts[0].isDestructive)
    }

    @Test("Renaming a column is not destructive")
    func renameIsNotDestructive() throws {
        let mock = MockPluginDriver()
        mock.modifyColumnHandler = { _, oldCol, newCol in
            "ALTER TABLE users RENAME COLUMN \(oldCol.name) TO \(newCol.name)"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let stmts = try generator.generate(changes: [
            .modifyColumn(old: makeColumn(name: "email"), new: makeColumn(name: "contact_email"))
        ])

        #expect(stmts.count == 1)
        #expect(!stmts[0].isDestructive)
    }

    @Test("Add column is not destructive")
    func addColumnNotDestructive() throws {
        let mock = MockPluginDriver()
        mock.addColumnHandler = { table, col in
            "ALTER TABLE \(table) ADD COLUMN \(col.name) \(col.dataType)"
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let column = makeColumn(name: "new_field")
        let stmts = try generator.generate(changes: [.addColumn(column)])

        #expect(stmts[0].isDestructive == false)
    }

    @Test("Modify primary key is destructive")
    func modifyPrimaryKeyIsDestructive() throws {
        let mock = MockPluginDriver()
        mock.modifyPrimaryKeyHandler = { table, _, newCols in
            [
                "ALTER TABLE \(table) DROP PRIMARY KEY",
                "ALTER TABLE \(table) ADD PRIMARY KEY (\(newCols.joined(separator: ", ")))"
            ]
        }

        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let stmts = try generator.generate(changes: [.modifyPrimaryKey(old: ["id"], new: ["id", "tenant_id"])])

        #expect(stmts.count == 2)
        #expect(stmts[0].isDestructive == true)
    }

    @Test("Empty changes produces empty result")
    func emptyChanges() throws {
        let mock = MockPluginDriver()
        let generator = SchemaStatementGenerator(tableName: "users", pluginDriver: mock)
        let stmts = try generator.generate(changes: [])

        #expect(stmts.isEmpty)
    }
}
