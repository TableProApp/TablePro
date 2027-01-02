//
//  SchemaOperationRefusalTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class RefusingDDLDriver: PluginDriverStub, @unchecked Sendable {
    var refuse: (PluginSchemaOperation) -> String? = { _ in nil }

    var currentSchema: String? { "public" }

    func ping() async throws {}
    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? { refuse(operation) }

    var checkRefusal: String?
    var checkConstraintRefusal: String? { checkRefusal }

    func generateCreateTableSQL(definition: PluginCreateTableDefinition) -> String? {
        "CREATE TABLE \(definition.tableName) (...)"
    }
    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String? {
        "ALTER TABLE \(table) ADD COLUMN \(column.name)"
    }
    func generateAddIndexSQL(table: String, index: PluginIndexDefinition) -> String? {
        "CREATE INDEX \(index.name) ON \(table)"
    }
    func generateModifyIndexSQL(table: String, oldIndexName: String, newIndex: PluginIndexDefinition) -> String? {
        "ALTER TABLE \(table) REPLACE INDEX \(oldIndexName) ON (\(newIndex.columns.joined(separator: ", ")))"
    }
    func generateAddCheckConstraintSQL(table: String, constraint: PluginCheckConstraintDefinition) -> String? {
        "ALTER TABLE \(table) ADD CONSTRAINT \(constraint.name) CHECK (\(constraint.expression))"
    }
    func generateDropCheckConstraintSQL(table: String, constraintName: String) -> String? {
        "ALTER TABLE \(table) DROP CONSTRAINT \(constraintName)"
    }
}

private enum RefusalReason {
    static let generated = "Column total is a generated column, which needs PostgreSQL 12 or later."
    static let brin = "BRIN indexes need PostgreSQL 9.5 or later."
    static let rename = "Renaming a check constraint needs PostgreSQL 9.2 or later."
}

@MainActor
struct SchemaOperationRefusalTests {
    private static let generatedReason = RefusalReason.generated
    private static let brinReason = RefusalReason.brin
    private static let renameReason = RefusalReason.rename

    private func legacyDriver() -> RefusingDDLDriver {
        let driver = RefusingDDLDriver()
        driver.refuse = { operation in
            switch operation {
            case .addColumn(let column):
                return column.isGenerated ? RefusalReason.generated : nil
            case .addIndex(let index):
                return index.indexType == "BRIN" ? RefusalReason.brin : nil
            case .renameCheckConstraint:
                return RefusalReason.rename
            @unknown default:
                return nil
            }
        }
        return driver
    }

    @Test("A foreign key and a new table are refused with the driver's own reason")
    func foreignKeyAndNewTableAreAsked() throws {
        let driver = RefusingDDLDriver()
        driver.refuse = { operation in
            switch operation {
            case .addForeignKey(let key): "key \(key.name)"
            case .createTable(let definition): "table \(definition.tableName)"
            default: nil
            }
        }
        let key = EditableForeignKeyDefinition(
            id: UUID(), name: "FK_LONG", columns: ["a"], referencedTable: "p", referencedColumns: ["id"],
            referencedSchema: nil, onDelete: .noAction, onUpdate: .noAction
        )
        #expect(SchemaOperationRefusal.reason(for: .addForeignKey(key), driver: driver) == "key FK_LONG")
        #expect(SchemaOperationRefusal.reason(for: .modifyForeignKey(old: key, new: key), driver: driver) == "key FK_LONG")
        #expect(SchemaOperationRefusal.reason(for: .deleteForeignKey(key), driver: driver) == nil)
        let definition = PluginCreateTableDefinition(tableName: "T_LONG", columns: [])
        #expect(SchemaOperationRefusal.reason(for: definition, driver: driver) == "table T_LONG")
    }

    private func column(_ name: String, generated: Bool) -> EditableColumnDefinition {
        var column = EditableColumnDefinition.placeholder()
        column.name = name
        column.dataType = "integer"
        if generated {
            column.generationKind = .stored
            column.generationExpression = "qty * price"
        }
        return column
    }

    private func index(_ name: String, type: EditableIndexDefinition.IndexType) -> EditableIndexDefinition {
        var index = EditableIndexDefinition.placeholder()
        index.name = name
        index.columns = ["qty"]
        index.type = type
        return index
    }

    private func constraint(_ name: String, _ expression: String) -> EditableCheckConstraintDefinition {
        EditableCheckConstraintDefinition(id: UUID(), name: name, expression: expression, columns: [], isValidated: true)
    }

    private func refusal(of change: SchemaChange, driver: RefusingDDLDriver) -> String? {
        do {
            _ = try SchemaStatementGenerator(tableName: "orders", pluginDriver: driver).generate(changes: [change])
            return nil
        } catch let error as SchemaOperationRefusedError {
            return error.reason
        } catch {
            return "unexpected: \(error.localizedDescription)"
        }
    }

    private func refusalOfBatch(_ changes: [SchemaChange], driver: RefusingDDLDriver) -> String? {
        do {
            _ = try SchemaStatementGenerator(tableName: "orders", pluginDriver: driver).generate(changes: changes)
            return nil
        } catch let error as SchemaOperationRefusedError {
            return error.reason
        } catch {
            return "unexpected: \(error.localizedDescription)"
        }
    }

    @Test("A refused column is reported with the driver's reason, not a generic unsupported message")
    func refusedColumnSurfacesReason() {
        #expect(refusal(of: .addColumn(column("total", generated: true)), driver: legacyDriver()) == Self.generatedReason)
        #expect(refusal(of: .addColumn(column("qty", generated: false)), driver: legacyDriver()) == nil)
    }

    @Test("A refused index is reported whether it is added or modified")
    func refusedIndexSurfacesReason() {
        let driver = legacyDriver()
        #expect(refusal(of: .addIndex(index("ix_brin", type: .brin)), driver: driver) == Self.brinReason)
        let modify = SchemaChange.modifyIndex(old: index("ix", type: .btree), new: index("ix", type: .brin))
        #expect(refusal(of: modify, driver: driver) == Self.brinReason)
        #expect(refusal(of: .addIndex(index("ix_btree", type: .btree)), driver: driver) == nil)
    }

    private func read(_ columns: [String], _ spelling: String, expressions: [String] = [], unique: Bool = false)
        -> EditableIndexDefinition {
        EditableIndexDefinition(
            id: UUID(), name: "ix", columns: columns, type: .btree, isUnique: unique, isPrimary: false, comment: nil,
            expressions: expressions, ddlMethodAndKeys: spelling
        )
    }

    @Test("An edit that would lose what only the server's own text says is refused, and says what", arguments: [
        ("USING btree (a, b DESC NULLS LAST)", "NULLS LAST"),
        ("USING btree (a, b NULLS FIRST) INCLUDE (c)", "NULLS FIRST"),
        (#"USING btree (a COLLATE "C" text_pattern_ops DESC, b)"#, #"COLLATE "C" text_pattern_ops"#),
        (#"USING btree ("a" public.my_ops NULLS FIRST, b)"#, "public.my_ops NULLS FIRST"),
        ("USING btree (a, b) NULLS NOT DISTINCT", "NULLS NOT DISTINCT"),
        ("(a COLLATE NOCASE DESC, [b] asc)", "COLLATE NOCASE"),
        ("USING btree (a, b) WITH (fillfactor='70')", "WITH (fillfactor='70')"),
        ("USING btree (a, b) INCLUDE (c) NULLS NOT DISTINCT WITH (fillfactor='70')", "NULLS NOT DISTINCT, WITH (fillfactor='70')"),
        ("(`a`, `b` DESC) USING BTREE COMMENT 'it''s (b)' INVISIBLE", "COMMENT 'it''s (b)' INVISIBLE"),
        ("([a], [b] DESC) INCLUDE ([c]) WITH (FILLFACTOR = 70, IGNORE_DUP_KEY = ON) DISABLED",
         "WITH (FILLFACTOR = 70, IGNORE_DUP_KEY = ON), DISABLED")
    ])
    func editsThatLoseAClauseAreRefused(spelling: String, clause: String) {
        let index = read(["a", "b"], spelling, unique: true)
        var edited = index
        edited.columns.append("qty")
        let reason = refusal(of: .modifyIndex(old: index, new: edited), driver: RefusingDDLDriver())
        #expect(reason?.contains("ix") == true)
        #expect(reason?.contains(" \(clause).") == true)
    }

    @Test("An edit that loses nothing isn't refused", arguments: [
        "USING btree (a, b DESC)", "(`a`, `b` DESC) USING BTREE", "(a, b asc)", #"(a, "b" DESC)"#
    ])
    func editsThatLoseNothingAreNotRefused(spelling: String) {
        let index = read(["a", "b"], spelling, unique: true)
        var edited = index
        edited.columns.append("qty")
        #expect(refusal(of: .modifyIndex(old: index, new: edited), driver: RefusingDDLDriver()) == nil)
    }

    @Test("A rename, a key taken out with its order, another type and a new index under the name all go through")
    func otherChangesGoThrough() {
        let index = read(["a", "b"], "USING btree (a, b DESC NULLS LAST)")
        func change(_ edit: (inout EditableIndexDefinition) -> Void) -> String? {
            var edited = index
            edit(&edited)
            return refusal(of: .modifyIndex(old: index, new: edited), driver: RefusingDDLDriver())
        }
        #expect(change { $0.name = "ix2" } == nil)
        #expect(change { $0.columns = ["a"] } == nil)
        #expect(change { $0.type = .hash } == nil)
        var replacement = index
        replacement.id = UUID()
        replacement.columns = ["b"]
        #expect(refusalOfBatch([.deleteIndex(index), .addIndex(replacement)], driver: RefusingDDLDriver()) == nil)
        let expression = read(["lower(a)"], "USING btree (lower((a)::text) NULLS FIRST)", expressions: ["lower(a)"])
        var edited = expression
        edited.columns.append("b")
        #expect(refusal(of: .modifyIndex(old: expression, new: edited), driver: RefusingDDLDriver())?
            .contains(" NULLS FIRST.") == true)
    }

    @Test("What follows an expression key is a clause too", arguments: [
        ("lower(email)", "USING btree (lower(email) text_pattern_ops)", "text_pattern_ops"),
        ("lower(email)", #"USING btree (lower((email)::text) COLLATE "C" DESC NULLS LAST)"#, #"COLLATE "C" NULLS LAST"#),
        ("(a || b)", "USING gist (((a || b)) public.gist_trgm_ops(siglen='32'))", "public.gist_trgm_ops(siglen='32')")
    ])
    func expressionKeysKeepTheirClauses(expression: String, spelling: String, clause: String) {
        let index = read([expression], spelling, expressions: [expression])
        var edited = index
        edited.columns.append("qty")
        #expect(refusal(of: .modifyIndex(old: index, new: edited), driver: RefusingDDLDriver())?
            .contains(" \(clause).") == true)
    }

    @Test("An expression key with nothing after it can still be edited", arguments: [
        ("lower(email)", "USING btree (lower((email)::text) DESC)"), ("a + b COLLATE NOCASE", "(a + b COLLATE NOCASE DESC)"),
        ("lower(`a`)", "((lower(`a`)) DESC) USING BTREE")
    ])
    func plainExpressionKeysAreEdited(expression: String, spelling: String) {
        let index = read([expression], spelling, expressions: [expression])
        var edited = index
        edited.columns.append("qty")
        #expect(refusal(of: .modifyIndex(old: index, new: edited), driver: RefusingDDLDriver()) == nil)
    }

    @Test("An index whose own text can't be read apart is renamed and not changed otherwise", arguments: [
        "USING btree (a)", "USING btree (a, other)", "USING btree"
    ])
    func unreadableSpellingIsRefused(spelling: String) {
        let index = read(["a", "b"], spelling)
        var edited = index
        edited.name = "ix2"
        #expect(refusal(of: .modifyIndex(old: index, new: edited), driver: RefusingDDLDriver()) == nil)
        edited.columns.append("qty")
        #expect(refusal(of: .modifyIndex(old: index, new: edited), driver: RefusingDDLDriver())?.contains("ix ") == true)
    }

    @Test("Another type drops PostgreSQL's operator class and options, and never a collation or MySQL's comment")
    func typeChangesKeepWhatFits() {
        func change(_ spelling: String) -> String? {
            let index = read(["a", "b"], spelling)
            var edited = index
            edited.type = .hash
            return refusal(of: .modifyIndex(old: index, new: edited), driver: RefusingDDLDriver())
        }
        #expect(change("USING btree (a text_ops, b) WITH (fillfactor='70')") == nil)
        #expect(change(#"USING btree (a COLLATE "C", b)"#)?.contains(#" COLLATE "C"."#) == true)
        #expect(change("(`a`, `b`) USING BTREE COMMENT 'x'")?.contains(" COMMENT 'x'.") == true)
    }

    @Test("A prefix length is a field")
    func prefixLengthIsNoClause() {
        var index = EditableIndexDefinition(
            id: UUID(), name: "ix", columns: ["a"], type: .btree, isUnique: false, isPrimary: false, comment: nil,
            columnPrefixes: ["a": 10], ddlMethodAndKeys: "(`a`(10) DESC) USING BTREE"
        )
        let old = index
        index.columns.append("qty")
        #expect(refusal(of: .modifyIndex(old: old, new: index), driver: RefusingDDLDriver()) == nil)
    }

    @Test("The review says what creating an index again can lose, only when an index changes")
    func reviewWarnsAboutAChangedIndex() {
        let old = read(["a"], "USING btree (a)")
        #expect(StructureSavePlan.warning(for: [.modifyIndex(old: old, new: old)]) != nil)
        #expect(StructureSavePlan.warning(for: [.addIndex(old), .deleteIndex(old)]) == nil)
    }

    @Test("An index edited in place and a dropped index reach the driver as their own operations")
    func modifyAndDropIndexReachTheDriver() {
        let driver = RefusingDDLDriver()
        driver.refuse = { operation in
            switch operation {
            case .modifyIndex(let old, let new): return "modify \(old.name) to \(new.name)"
            case .dropIndex(let index) where index.name == "ix_old": return "drop \(index.name)"
            default: return nil
            }
        }
        let modify = SchemaChange.modifyIndex(old: index("ix", type: .btree), new: index("ix", type: .hash))

        #expect(refusal(of: modify, driver: driver) == "modify ix to ix")
        #expect(refusal(of: .deleteIndex(index("ix_old", type: .btree)), driver: driver) == "drop ix_old")
    }

    // A replacement is a drop and an add, so an index the driver will not drop is refused for that,
    // ahead of the advice about replacing it. DynamoDB answered a local index's replacement with
    // "delete it and save", and the delete was then refused for a different reason.
    @Test("Replacing an index asks first whether the old one can be dropped")
    func replacementAsksTheDropFirst() {
        let driver = RefusingDDLDriver()
        driver.refuse = { operation in
            switch operation {
            case .dropIndex(let index): return "drop \(index.name)"
            case .modifyIndex: return "replace"
            default: return nil
            }
        }
        let modify = SchemaChange.modifyIndex(old: index("ix", type: .btree), new: index("ix", type: .hash))

        #expect(refusal(of: modify, driver: driver) == "drop ix")
    }

    @Test("An index deleted and added back under its name asks the driver about one replacement")
    func sameNameDropAndAddAskForAReplacement() {
        let driver = RefusingDDLDriver()
        driver.refuse = { operation in
            guard case .modifyIndex(let old, _) = operation else { return nil }
            return "replace \(old.name)"
        }
        var replacement = index("ix", type: .btree)
        replacement.columns = ["total"]

        #expect(refusalOfBatch([.deleteIndex(index("ix", type: .btree)), .addIndex(replacement)], driver: driver) == "replace ix")
    }

    @Test("What the driver is asked about and the statements it writes describe the same replacement")
    func refusalAndStatementsAgreeOnTheReplacement() throws {
        let driver = RefusingDDLDriver()
        var asked: [String] = []
        driver.refuse = { operation in
            switch operation {
            case .modifyIndex(let old, let new): asked.append("modify \(old.name) \(old.columns) to \(new.columns)")
            case .addIndex(let index): asked.append("add \(index.name)")
            case .dropIndex(let index): asked.append("drop \(index.name)")
            default: break
            }
            return nil
        }
        var replacement = index("ix", type: .btree)
        replacement.columns = ["total"]

        let statements = try SchemaStatementGenerator(tableName: "orders", pluginDriver: driver)
            .generate(changes: [.addIndex(replacement), .deleteIndex(index("ix", type: .btree))])

        #expect(asked == ["drop ix", "modify ix [\"qty\"] to [\"total\"]", "add ix"])
        #expect(statements.map(\.sql) == ["ALTER TABLE orders REPLACE INDEX ix ON (total);"])
    }

    @Test("Indexes deleted and added under different names are not asked about as a replacement")
    func differentNamesAreNotAReplacement() {
        let driver = RefusingDDLDriver()
        var askedAboutReplacement = false
        driver.refuse = { operation in
            if case .modifyIndex = operation { askedAboutReplacement = true }
            return nil
        }

        _ = refusalOfBatch([.deleteIndex(index("ix_a", type: .btree)), .addIndex(index("ix_b", type: .btree))], driver: driver)
        #expect(!askedAboutReplacement)
    }

    // Measured on MariaDB 13.0.2: with a column change in the same save the replacement splits,
    // `DROP INDEX PRIMARY` commits, `ADD UNIQUE INDEX PRIMARY` fails with ERROR 1280, and the table
    // is left with no key. The one-statement form fails the same way and keeps the key.
    @Test("A copy of MySQL's PRIMARY row put in place of the original is refused before anything runs")
    func mysqlPrimaryReplacementIsRefused() {
        let reason = "PRIMARY is the primary key's name, and no other index can take it."
        let driver = RefusingDDLDriver()
        driver.refuse = { operation in
            guard case .addIndex(let index) = operation,
                  index.name.caseInsensitiveCompare("PRIMARY") == .orderedSame else { return nil }
            return reason
        }
        var primary = index("PRIMARY", type: .btree)
        primary.isPrimary = true
        var copy = primary.withNewIdentity()
        copy.isPrimary = false
        #expect(copy.toPlugin().name == "PRIMARY")

        #expect(refusalOfBatch([.addIndex(copy), .deleteIndex(primary)], driver: driver) == reason)
        #expect(refusalOfBatch(
            [.addIndex(copy), .deleteIndex(primary), .addColumn(column("qty", generated: false))], driver: driver
        ) == reason)
    }

    @Test("A changed and a removed column reach the driver as their own operations")
    func modifyAndDropColumnReachTheDriver() {
        let driver = RefusingDDLDriver()
        driver.refuse = { operation in
            switch operation {
            case .modifyColumn(let old, let new): return "rename \(old.name) to \(new.name)"
            case .dropColumn(let column): return "drop \(column.name)"
            default: return nil
            }
        }
        let rename = SchemaChange.modifyColumn(old: column("qty", generated: false), new: column("quantity", generated: false))

        #expect(refusal(of: rename, driver: driver) == "rename qty to quantity")
        #expect(refusal(of: .deleteColumn(column("total", generated: false)), driver: driver) == "drop total")
    }

    @Test("A save's operations reach the driver in the order its statements run")
    func operationsFollowStatementOrder() {
        let generator = SchemaStatementGenerator(tableName: "orders", pluginDriver: RefusingDDLDriver())
        let operations = generator.orderedOperations(for: [
            .addIndex(index("ix_new", type: .btree)),
            .modifyColumn(old: column("a", generated: false), new: column("b", generated: false)),
            .addColumn(column("c", generated: false)),
            .deleteColumn(column("d", generated: false)),
            .deleteIndex(index("ix_old", type: .btree))
        ])
        let names: [String] = operations.map { operation in
            switch operation {
            case .dropIndex(let index): return "dropIndex \(index.name)"
            case .dropColumn(let column): return "dropColumn \(column.name)"
            case .modifyColumn(let old, let new): return "modifyColumn \(old.name) \(new.name)"
            case .addColumn(let column): return "addColumn \(column.name)"
            case .addIndex(let index): return "addIndex \(index.name)"
            default: return "other"
            }
        }
        #expect(names == ["dropIndex ix_old", "dropColumn d", "modifyColumn a b", "addColumn c", "addIndex ix_new"])
    }

    @Test("Only a renamed check constraint is an operation, and key changes are none")
    func constraintAndKeyChangesAreNotOperations() {
        let renamed = SchemaChange.modifyCheckConstraint(old: constraint("ck_a", "qty > 0"), new: constraint("ck_b", "qty > 0"))
        let rewritten = SchemaChange.modifyCheckConstraint(old: constraint("ck_a", "qty > 0"), new: constraint("ck_a", "qty > 1"))
        #expect(SchemaOperationRefusal.operations(for: renamed).count == 1)
        #expect(SchemaOperationRefusal.operations(for: rewritten).isEmpty)
        #expect(SchemaOperationRefusal.operations(for: .addCheckConstraint(constraint("ck", "qty > 0"))).isEmpty)
        #expect(SchemaOperationRefusal.operations(for: .modifyPrimaryKey(old: ["a"], new: ["b"])).isEmpty)
    }

    @Test("A check the server does not enforce is refused when the change drops it and adds it back enforced")
    func unenforcedCheckIsRefusedForADropAndAdd() {
        var unenforced = constraint("ck_a", "qty > 0")
        unenforced.isValidated = false
        let driver = RefusingDDLDriver()
        let rewritten = SchemaChange.modifyCheckConstraint(old: unenforced, new: constraint("ck_a", "qty > 1"))
        // This driver has no rename, so a rename is a drop and an add as well.
        let renamed = SchemaChange.modifyCheckConstraint(old: unenforced, new: constraint("ck_b", "qty > 0"))
        let enforced = SchemaChange.modifyCheckConstraint(old: constraint("ck_a", "qty > 0"), new: constraint("ck_a", "qty > 1"))
        #expect(refusal(of: rewritten, driver: driver)?.contains("ck_a") == true)
        #expect(refusal(of: renamed, driver: driver)?.contains("ck_a") == true)
        #expect(refusal(of: enforced, driver: driver) == nil)
    }

    @Test("A refusal is reported ahead of a change in the same save that the driver cannot generate")
    func refusalWinsOverUngeneratableChange() {
        let unsupportedDrop = SchemaChange.deleteIndex(index("ix_old", type: .btree))
        let refusedAdd = SchemaChange.addIndex(index("ix_brin", type: .brin))
        #expect(refusal(of: unsupportedDrop, driver: legacyDriver())?.hasPrefix("unexpected:") == true)
        #expect(refusalOfBatch([unsupportedDrop, refusedAdd], driver: legacyDriver()) == Self.brinReason)
    }

    @Test("A refused rename stays refused and never turns into a drop and re-add")
    func refusedRenameIsNotDroppedAndReAdded() {
        let rename = SchemaChange.modifyCheckConstraint(old: constraint("ck_a", "qty > 0"), new: constraint("ck_b", "qty > 0"))
        #expect(refusal(of: rename, driver: legacyDriver()) == Self.renameReason)
    }

    @Test("An expression change is a drop and re-add, which a rename refusal does not block")
    func expressionChangeIsNotARename() throws {
        let change = SchemaChange.modifyCheckConstraint(old: constraint("ck_a", "qty > 0"), new: constraint("ck_a", "qty > 1"))
        let statements = try SchemaStatementGenerator(tableName: "orders", pluginDriver: legacyDriver())
            .generate(changes: [change])
        #expect(statements.map(\.sql) == [
            "ALTER TABLE orders DROP CONSTRAINT ck_a;",
            "ALTER TABLE orders ADD CONSTRAINT ck_a CHECK (qty > 1);"
        ])
    }

    @Test("A driver that never refuses generates as before")
    func defaultDriverRefusesNothing() throws {
        let statements = try SchemaStatementGenerator(tableName: "orders", pluginDriver: RefusingDDLDriver())
            .generate(changes: [.addColumn(column("total", generated: true))])
        #expect(statements.map(\.sql) == ["ALTER TABLE orders ADD COLUMN total;"])
    }

    @Test("Create Table names a refused column instead of saying the database cannot create tables")
    func createTableNamesRefusedColumn() {
        let plan = CreateTablePlan(
            definition: PluginCreateTableDefinition(
                tableName: "orders",
                columns: [column("qty", generated: false).toPlugin(), column("total", generated: true).toPlugin()],
                primaryKeyColumns: []
            ),
            indexes: [],
            issues: []
        )
        let composed = CreateTableStatementComposer.compose(plan: plan, driver: legacyDriver(), schema: nil)
        #expect(composed.statements.isEmpty)
        #expect(composed.issues.map(\.message) == [Self.generatedReason])
        #expect(composed.issues.first?.section == .columns)
    }

    @Test("Create Table flags a refused index on its own row and still creates the table")
    func createTableFlagsRefusedIndexRow() {
        let plan = CreateTablePlan(
            definition: PluginCreateTableDefinition(
                tableName: "orders",
                columns: [column("qty", generated: false).toPlugin()],
                primaryKeyColumns: []
            ),
            indexes: [index("ix_btree", type: .btree).toPlugin(), index("ix_brin", type: .brin).toPlugin()],
            issues: []
        )
        let composed = CreateTableStatementComposer.compose(plan: plan, driver: legacyDriver(), schema: nil)
        #expect(composed.statements == ["CREATE TABLE orders (...)", "CREATE INDEX ix_btree ON orders"])
        #expect(composed.issues.count == 1)
        #expect(composed.issues.first?.section == .indexes)
        #expect(composed.issues.first?.row == 1)
        #expect(composed.issues.first?.message == Self.brinReason)
    }

    @Test("Schema sync refuses to create a table the target cannot hold, naming table and reason")
    func schemaSyncRefusesCreateTable() {
        let snapshot = TableStructureSnapshot(name: "orders", columns: [column("total", generated: true)])
        let builder = SchemaSyncScriptBuilder(targetDriver: legacyDriver(), targetDatabaseType: .postgresql, targetSchema: nil)
        do {
            _ = try builder.build(operations: [.createTable(snapshot)], foreignKeysByTable: [:])
            Issue.record("expected a refusal")
        } catch {
            #expect(error.localizedDescription.contains("orders"))
            #expect(error.localizedDescription.contains(Self.generatedReason))
        }
    }

    @Test("Schema sync refuses to add a column the target cannot hold")
    func schemaSyncRefusesAlterTable() {
        let builder = SchemaSyncScriptBuilder(targetDriver: legacyDriver(), targetDatabaseType: .postgresql, targetSchema: nil)
        do {
            _ = try builder.build(
                operations: [.alterTable(name: "orders", schema: nil, changes: [.addColumn(column("total", generated: true))])],
                foreignKeysByTable: [:]
            )
            Issue.record("expected a refusal")
        } catch {
            #expect(error.localizedDescription == Self.generatedReason)
        }
    }

    // The server in front of the user, not the engine: MySQL before 8.0.16 answers `Query OK` to
    // an `ADD CONSTRAINT ... CHECK` and throws the clause away.
    @Test("A server with no check constraints refuses every check change at save time")
    func serverWithoutChecksRefusesCheckChanges() {
        let driver = legacyDriver()
        driver.checkRefusal = "Check constraints need MySQL 8.0.16 or later."
        let added = constraint("c", "x > 0")
        #expect(refusal(of: .addCheckConstraint(added), driver: driver) == driver.checkRefusal)
        #expect(refusal(of: .deleteCheckConstraint(added), driver: driver) == driver.checkRefusal)
        let renamed = constraint("d", "x > 0")
        #expect(refusal(of: .modifyCheckConstraint(old: added, new: renamed), driver: driver) == driver.checkRefusal)
        let rewritten = constraint("c", "x > 1")
        #expect(refusal(of: .modifyCheckConstraint(old: added, new: rewritten), driver: driver) == driver.checkRefusal)
        #expect(refusal(of: .addColumn(column("qty", generated: false)), driver: driver) == nil)
    }

    @Test("A server that keeps check constraints refuses none of them")
    func serverWithChecksRefusesNothing() {
        let driver = legacyDriver()
        let added = constraint("c", "x > 0")
        #expect(refusal(of: .addCheckConstraint(added), driver: driver) == nil)
        #expect(refusal(of: .deleteCheckConstraint(added), driver: driver) == nil)
        #expect(refusal(
            of: .modifyCheckConstraint(old: added, new: constraint("c", "x > 1")), driver: driver
        ) == nil)
    }
}
