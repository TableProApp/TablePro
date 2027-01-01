//
//  SQLiteTableRebuildPlanner.swift
//  TableProPluginKit
//

import Foundation

/// Builds SQLite's documented table-rebuild script.
///
/// SQLite's `ALTER TABLE` can rename a table, rename a column, add a column, drop a column, and
/// since 3.53 add or drop a `CHECK` or `NOT NULL`. Everything else changes by creating the table
/// again the way it should be, copying the rows into it, dropping the original and renaming. That
/// is the procedure SQLite's own `ALTER TABLE` documentation prescribes, in its order, and it is
/// shared by every SQLite-derived driver.
///
/// Three details in that order are load bearing, each measured against 3.54:
///
/// `PRAGMA foreign_keys = off` runs **before** the transaction opens, never inside it. `DROP TABLE`
/// performs an implicit `DELETE FROM`, which fires `ON DELETE CASCADE` on every table referencing
/// this one, and the pragma is silently ignored inside a transaction. Measured on a parent with two
/// cascading children: pragma first leaves both rows, pragma inside the transaction leaves none,
/// and `PRAGMA defer_foreign_keys = 1` leaves none either, because deferring enforcement does not
/// stop the implicit delete. DB Browser for SQLite shipped that data loss.
///
/// The copy names `rowid` explicitly, on every rowid table. A column list without it renumbers
/// every row, because the new table assigns its own; measured, a table whose second row was deleted
/// came back with its third row renumbered from 3 to 2. Where the table has no `INTEGER PRIMARY
/// KEY` the rowid is the only row identity the app has, so renumbering silently repoints an open
/// grid's selection and its pending edits. A `WITHOUT ROWID` table has no rowid and is copied
/// without one.
///
/// A change to the foreign keys ends in `PRAGMA foreign_key_check`, scoped to this table. Adding a
/// key that the table's own rows violate otherwise succeeds and commits, leaving a table whose data
/// breaks its own constraint. Scoped to this table because the whole-database form cannot be
/// trusted: measured, it aborts with "foreign key mismatch" and returns no rows at all when any key
/// anywhere in the database is structurally invalid, so one unrelated bad key hides every real
/// violation.
///
/// That one check answers both ways a new key can be wrong, which is why the plan asks SQLite
/// rather than reimplementing its rules. A key whose rows have no matching parent comes back as
/// rows. A key whose parent columns are not a primary key or a unique index raises "foreign key
/// mismatch" instead, measured, and inside a transaction as well; SQLite accepts such a key at
/// `CREATE TABLE` while enforcement is off and only fails much later, on an unrelated write.
public enum SQLiteTableRebuildPlanner {
    /// What a rebuild of one table needs to know, gathered in one pass.
    ///
    /// Every SQLite-derived driver answers these queries identically, so they share one
    /// implementation rather than carrying a copy each.
    public struct Context: Sendable {
        public let parsed: SQLiteTableDDL.Parsed
        /// The columns `INSERT` may name, by their current names. A generated column is absent:
        /// `INSERT` refuses one, so listing it fails the whole rebuild.
        public let copyableColumns: [String]
        /// The `CREATE INDEX` and `CREATE TRIGGER` statements `DROP TABLE` takes with it.
        public let dependentObjectSQL: [String]
        /// The table's `sqlite_sequence` value, for an `AUTOINCREMENT` table. Nil for every other.
        public let autoincrementHighWaterMark: Int64?
        /// What `PRAGMA foreign_keys` read before the rebuild, so the epilogue puts it back rather
        /// than forcing it on.
        public let foreignKeysWereOn: Bool

        /// What `PRAGMA legacy_alter_table` read before the rebuild. The plan sets it both ways and
        /// it survives the commit, so the epilogue has to put the connection back as it found it.
        public let legacyAlterTableWasOn: Bool

        /// One statement per dependent view and per table carrying a trigger, which compiles that
        /// object's body without running it. Run after the column `ALTER`s so an object the edit
        /// broke fails the transaction instead of being committed broken.
        public let dependentValidationSQL: [String]

        // Nil in a context that wasn't read from a database, whose script then can't tell whether the table changed.
        internal var stored: [StoredObject]?
        internal var referencingTables: [String] = []
        internal var neededBy: [String] = []
        internal var primaryKey: [String] = []
        // A key to columns that aren't unique makes SQLite refuse to check its whole table.
        internal var uncheckableTables: Set<String> = []

        public init(
            parsed: SQLiteTableDDL.Parsed,
            copyableColumns: [String],
            dependentObjectSQL: [String],
            autoincrementHighWaterMark: Int64?,
            foreignKeysWereOn: Bool,
            legacyAlterTableWasOn: Bool,
            dependentValidationSQL: [String]
        ) {
            self.parsed = parsed
            self.copyableColumns = copyableColumns
            self.dependentObjectSQL = dependentObjectSQL
            self.autoincrementHighWaterMark = autoincrementHighWaterMark
            self.foreignKeysWereOn = foreignKeysWereOn
            self.legacyAlterTableWasOn = legacyAlterTableWasOn
            self.dependentValidationSQL = dependentValidationSQL
        }

        /// The initializer as it shipped before a plan set `legacy_alter_table` or revalidated the
        /// table's dependents.
        ///
        /// Kept at its exact original signature, because a plugin built against the earlier
        /// PluginKit references that mangled symbol; adding defaulted parameters to it replaces the
        /// symbol rather than preserving it. The pragma reads as already-on so a plan built this
        /// way restores the value the connection almost certainly had, and skips the dependent
        /// checks it has no list for.
        @_disfavoredOverload
        public init(
            parsed: SQLiteTableDDL.Parsed,
            copyableColumns: [String],
            dependentObjectSQL: [String],
            autoincrementHighWaterMark: Int64?,
            foreignKeysWereOn: Bool
        ) {
            self.init(
                parsed: parsed,
                copyableColumns: copyableColumns,
                dependentObjectSQL: dependentObjectSQL,
                autoincrementHighWaterMark: autoincrementHighWaterMark,
                foreignKeysWereOn: foreignKeysWereOn,
                legacyAlterTableWasOn: true,
                dependentValidationSQL: []
            )
        }
    }

    internal struct StoredObject: Sendable, Equatable {
        let type: String
        let name: String
        let sql: String
    }

    // A column of one of these names hides it, and the rowid still has the others.
    private static let rowidNames = ["rowid", "_rowid_", "oid"]

    public static func plan(
        tableName: String,
        context: Context,
        respecification: PluginTableRespecification,
        renderColumn: (PluginColumnDefinition) -> String,
        isRunnable: Bool
    ) -> PluginColumnReorderPlan? {
        guard !respecification.isEmpty else { return nil }

        /// A rename and a drop are left out of the new definition on purpose: each runs as its own
        /// `ALTER TABLE` after the rebuild, which is the only thing that carries the change into
        /// every index, trigger and view. So the new table is built under the columns' CURRENT
        /// names, and anything the save expressed in FINAL names is mapped back.
        let toCurrentName = respecification.renamedColumns.reduce(into: [String: String]()) {
            $0[$1.value.lowercased()] = $1.key
        }
        guard let respecified = SQLiteTableDDL.respecified(
            context.parsed,
            tableName: temporaryName(for: tableName),
            respecification: respecification.namedAsBuilt(using: toCurrentName),
            renderColumn: renderColumn
        ) else { return nil }

        let quotedOriginal = SQLiteTableDDL.quote(tableName)
        let quotedTemporary = SQLiteTableDDL.quote(temporaryName(for: tableName))

        let copyable = Set(context.copyableColumns.map { $0.lowercased() })
        let carried = respecified.carriedColumns.filter { copyable.contains($0.sourceName.lowercased()) }

        /// Every column the engine reports must be carried or explicitly dropped.
        ///
        /// A column the parser did not recognise is absent from `carriedColumns`, so the rebuilt
        /// table would still declare it while the `INSERT` never named it, replacing every value
        /// with NULL. Refusing here turns any gap between what the engine reports and what the
        /// parser understood into a failure to plan rather than silent data loss.
        let dropped = Set(respecification.droppedColumns.map { $0.lowercased() })
        let accountedFor = Set(carried.map { $0.sourceName.lowercased() }).union(dropped)
        guard copyable.isSubset(of: accountedFor) else { return nil }
        var targetColumns = carried.map { SQLiteTableDDL.quote($0.name) }
        let numbered = columnThatBecomesTheRowid(context: context, respecification: respecification)?.lowercased()
        var sourceColumns = carried.map { column in
            let quoted = SQLiteTableDDL.quote(column.sourceName)
            // The rowid takes a NULL and gives the row a number, and refuses a text.
            return column.sourceName.lowercased() == numbered ? "ifnull(\(quoted), 'NULL')" : quoted
        }

        if let rowid = rowidName(context: context, respecified: respecified, respecification: respecification) {
            targetColumns.insert(rowid, at: 0)
            sourceColumns.insert(rowid, at: 0)
        }
        guard !targetColumns.isEmpty else { return nil }

        /// `legacy_alter_table` is on for the table rename and off for the column ones, and both
        /// settings are load bearing. Measured on 3.54: at 0 the `RENAME TO` fails with "error in
        /// view v: no such table: main.t", because the view still points at the table the rebuild
        /// just dropped; at 1 a later `DROP COLUMN` silently leaves a dependent trigger or view
        /// broken instead of refusing. Relying on the connection's inherited value is not an
        /// option either way: Apple's libsqlite3 defaults it to 1 and upstream defaults it to 0.
        let createIndex = 1, copyIndex = 2, dropIndex = 3
        // OR ABORT, or a constraint's own ON CONFLICT IGNORE or REPLACE drops rows from the copy without an error.
        var statements = [
            "PRAGMA legacy_alter_table = on",
            respecified.createTableSQL,
            """
            INSERT OR ABORT INTO \(quotedTemporary) (\(targetColumns.joined(separator: ", "))) \
            SELECT \(sourceColumns.joined(separator: ", ")) FROM \(quotedOriginal)
            """,
            "DROP TABLE \(quotedOriginal)",
            "ALTER TABLE \(quotedTemporary) RENAME TO \(quotedOriginal)"
        ]

        /// `DROP TABLE` takes the table's `sqlite_sequence` row with it, so the rebuilt table is
        /// seeded from the rows that were copied rather than from the highest id ever issued.
        /// Measured: a table whose last row was deleted comes back one lower and the next insert
        /// reuses an id that was already handed out, which is the one thing `AUTOINCREMENT`
        /// promises will not happen.
        if let highWaterMark = context.autoincrementHighWaterMark {
            statements.append("""
                UPDATE sqlite_sequence SET seq = \(highWaterMark) WHERE name = '\(escapeLiteral(tableName))'
                """)
        }
        statements.append(contentsOf: context.dependentObjectSQL)
        let recreated = ["table \(tableName)"]
            + (context.stored ?? []).filter { $0.type != "table" }.map { "\($0.type) \($0.name)" }
        var notes = [
            SQLiteRebuildScript.Note(
                statement: statements.count - 1,
                sql: SQLiteRebuildScript.names(recreated, without: temporaryName(for: tableName))
            )
        ]

        /// Now the edits only `ALTER TABLE` can make correctly. SQLite rewrites the column's name
        /// through every index, trigger and view itself, which is why they run here rather than
        /// inside the new definition. Off for `legacy_alter_table`, or a drop that breaks a
        /// dependent succeeds silently.
        if !respecification.renamedColumns.isEmpty || !respecification.droppedColumns.isEmpty {
            statements.append("PRAGMA legacy_alter_table = off")
        }
        /// Drops go first. A save that renames `a` to `b` while dropping the existing `b` is valid,
        /// and issuing the rename first makes SQLite refuse it as a duplicate column name.
        for column in respecification.droppedColumns.sorted() {
            statements.append("ALTER TABLE \(quotedOriginal) DROP COLUMN \(SQLiteTableDDL.quote(column))")
        }
        for (from, to) in respecification.renamedColumns.sorted(by: { $0.key < $1.key }) {
            statements.append(SQLiteTableDDL.renameColumnStatement(table: tableName, from: from, to: to))
        }
        if !respecification.renamedColumns.isEmpty || !respecification.droppedColumns.isEmpty {
            let kept = context.parsed.columnNames.filter { !dropped.contains($0.lowercased()) }
            let columns = kept.map { respecification.renamedColumns[$0] ?? $0 } + respecification.addedColumns.map(\.name)
            notes.append(SQLiteRebuildScript.Note(
                statement: statements.count - 1,
                sql: SQLiteRebuildScript.columns(columns, of: tableName)
            ))
        }

        /// Compiling each dependent object's body catches what the `ALTER`s do not refuse. Measured:
        /// a trigger on ANOTHER table that inserts a positional row into this one keeps compiling
        /// past a dropped column until its body is prepared, and a view declared with an explicit
        /// column list breaks on the count. Both commit silently otherwise.
        if !respecification.droppedColumns.isEmpty {
            statements.append(contentsOf: context.dependentValidationSQL)
        }

        var caveats = respecified.caveats
        /// A plan TablePro cannot run is handed to the user as a script, and an editor's Run All
        /// treats the check's rows as an ordinary result rather than a refusal. The check still
        /// reports the problem; nothing stops the commit but the person reading it.
        if !isRunnable, respecification.touchesForeignKeys {
            caveats.append(
                String(
                    localized: """
                        Read the foreign key check at the end of this script before committing. Run \
                        in an editor it reports the rows that break the new key, but it does not \
                        stop the script.
                        """
                )
            )
        }
        /// A type change is a data migration, not a metadata edit: the copy re-applies the new
        /// column's affinity to every value. Measured on 3.54, TEXT '007' copied into an INTEGER
        /// column becomes 7, and there is no undo.
        if respecification.retypesAColumn {
            caveats.append(
                String(
                    localized: """
                        Changing a column's type re-reads every value in it. Text that looks like a \
                        number becomes one, so '007' is stored as 7.
                        """
                )
            )
        }
        if respecification.columnOrder != nil {
            caveats.append(
                String(localized: "A view that selects * from this table will return its columns in the new order.")
            )
        }

        /// Checked after a retype as well as after a key change. Measured: copying a child's TEXT '007' into an INTEGER
        /// column stores 7, which no longer matches a parent's TEXT '007', and the copy runs with enforcement off so
        /// nothing else would notice. A retyped parent column breaks the keys of other tables the same way.
        let concerned: [String] = if respecification.retypesAColumn {
            [tableName] + context.referencingTables
        } else {
            respecification.touchesForeignKeys ? [tableName] : []
        }
        let keyTables = concerned.filter { table in
            !context.uncheckableTables.contains(table) || (table == tableName && respecification.touchesForeignKeys)
        }
        let unchecked = concerned.filter { !keyTables.contains($0) }
        if !unchecked.isEmpty {
            caveats.append(String(
                format: String(
                    localized: """
                        SQLite can't check the foreign keys of %@, because one of them points at columns that aren't \
                        unique. Rows there may no longer match after this change.
                        """
                ),
                unchecked.joined(separator: ", ")
            ))
        }

        let temporary = SQLiteRebuildScript.literal(temporaryName(for: tableName))
        return PluginColumnReorderPlan(
            statements: statements,
            prologue: ["PRAGMA foreign_keys = off"],
            epilogue: [
                "PRAGMA legacy_alter_table = \(context.legacyAlterTableWasOn ? "on" : "off")",
                "PRAGMA foreign_keys = \(context.foreignKeysWereOn ? "on" : "off")"
            ],
            compensation: [],
            isTransactional: true,
            cost: .tableRebuild,
            caveats: caveats,
            isRunnable: isRunnable,
            verifications: keyTables.map { foreignKeyCheck(on: SQLiteTableDDL.quote($0)) },
            rebuildScript: SQLiteRebuildScript(
                keepsTransaction: isRunnable,
                createIndex: createIndex,
                copyIndex: copyIndex,
                dropIndex: dropIndex,
                nameTaken: "SELECT count(*), 0 FROM sqlite_master WHERE name = \(temporary) COLLATE NOCASE",
                unchanged: context.stored.map { unchanged($0, tableName: tableName) },
                sameKeys: respecification.retypesAColumn
                    ? sameKeys(context.referencingTables, tableName: tableName) : nil,
                rows: "SELECT (SELECT count(*) FROM \(quotedTemporary)), (SELECT count(*) FROM \(quotedOriginal))",
                notes: notes,
                keyTables: keyTables,
                keepsKeys: !respecification.touchesForeignKeys,
                neededBy: context.neededBy
            )
        )
    }

    // The app compares a fingerprint before it runs the plan. A script can be run much later.
    private static func unchanged(_ stored: [StoredObject], tableName: String) -> String {
        let list = stored.map { SQLiteRebuildScript.literal($0.sql) }.joined(separator: ", ")
        return """
            SELECT sum(CASE WHEN sql IN (\(list)) THEN 1 ELSE -1 END), \(stored.count) FROM sqlite_master \
            WHERE tbl_name = \(SQLiteRebuildScript.literal(tableName)) COLLATE NOCASE AND sql IS NOT NULL
            """
    }

    // Only the tables that pointed here when the script was written have their keys checked after a new type.
    private static func sameKeys(_ referencing: [String], tableName: String) -> String {
        let known = ([tableName] + referencing).map(SQLiteRebuildScript.literal).joined(separator: ", ")
        return """
            SELECT count(*), 0 FROM sqlite_master m, pragma_foreign_key_list(m.name, 'main') f \
            WHERE m.type = 'table' AND f."table" = \(SQLiteRebuildScript.literal(tableName)) COLLATE NOCASE \
            AND m.name COLLATE NOCASE NOT IN (\(known))
            """
    }

    private static func foreignKeyCheck(on quotedTable: String) -> PluginPlanVerification {
        PluginPlanVerification(
            sql: foreignKeyCheckSQL(on: quotedTable),
            failureMessageFormat: String(
                localized: """
                    %lld rows do not match the foreign keys this change asks for, so nothing was \
                    changed. Correct or remove those rows, then try again.
                    """
            )
        )
    }

    private static func foreignKeyCheckSQL(on quotedTable: String) -> String {
        "PRAGMA foreign_key_check(\(quotedTable))"
    }

    /// The name the rebuilt table is created under before it takes the original's place.
    public static func temporaryName(for tableName: String) -> String {
        "_tablepro_rebuild_\(tableName)"
    }

    internal static func escapeLiteral(_ value: String) -> String {
        PluginSQLQuoting.stringLiteralBody(value)
    }

    /// The name the copy gives the rowid, which every rowid table needs and no other table can accept.
    ///
    /// Named even when the table has an `INTEGER PRIMARY KEY`, which *is* the rowid and would carry
    /// it anyway. Measured on 3.54: naming both writes the same value twice and is accepted, while
    /// deciding not to name it cannot be done safely, because `INTEGER PRIMARY KEY DESC` is **not**
    /// an alias (its rowid runs independently) and `PRAGMA table_xinfo` reports it identically to
    /// one that is. Skipping the copy on that table renumbers every row.
    private static func rowidName(
        context: Context,
        respecified: SQLiteRespecifiedTable,
        respecification: PluginTableRespecification
    ) -> String? {
        guard SQLiteTableDDL.isRowidTable(context.parsed) else { return nil }
        /// A column the save *adds* under one of these names shadows the alias in the new table just
        /// as an existing one does, so it counts here too.
        let taken = respecified.carriedColumns.flatMap { [$0.name, $0.sourceName] }
            + respecification.addedColumns.map(\.name)
        return rowidNames.first { name in !taken.contains { $0.lowercased() == name } }
    }

    // INT PRIMARY KEY is a column of its own and INTEGER PRIMARY KEY is the rowid, unless DESC follows it.
    private static func columnThatBecomesTheRowid(
        context: Context,
        respecification: PluginTableRespecification
    ) -> String? {
        guard SQLiteTableDDL.isRowidTable(context.parsed),
              context.primaryKey.count == 1, let key = context.primaryKey.first?.lowercased(),
              let altered = respecification.alteredColumns.first(where: { $0.column.lowercased() == key }),
              altered.type?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "integer",
              let entry = context.parsed.entries.first(where: { $0.columnName?.lowercased() == key })
        else { return nil }
        let keywords = SQLiteTokenizer.tokenize(entry.text).map(\.keyword)
        let descending = zip(keywords, zip(keywords.dropFirst(), keywords.dropFirst(2))).contains { first, rest in
            first == "PRIMARY" && rest.0 == "KEY" && rest.1 == "DESC"
        }
        return descending ? nil : altered.column
    }
}

public extension SQLiteTableRebuildPlanner {
    /// Gathers what a rebuild of `tableName` needs from `sqlite_master` and the table's pragmas.
    ///
    /// Nil when the stored statement is one a rebuild would destroy rather than reproduce: a
    /// virtual table, whose module arguments parse exactly like a column list, or a
    /// `CREATE TABLE … AS SELECT`, which has no column list at all.
    static func context(
        tableName: String,
        execute: (String) async throws -> PluginQueryResult
    ) async throws -> Context? {
        let literal = escapeLiteral(tableName)
        let quoted = SQLiteTableDDL.quote(tableName)

        let createSQL = try await execute("""
            SELECT sql FROM sqlite_master WHERE type = 'table' AND name = '\(literal)'
            """).rows.first?[safe: 0]?.asText
        guard let createSQL, let parsed = SQLiteTableDDL.parse(createTableSQL: createSQL) else { return nil }

        /// `table_xinfo` rather than `table_info`, which omits a generated column entirely.
        let columns = try await execute("PRAGMA table_xinfo(\(quoted))").rows
        let copyable = columns.compactMap { row -> String? in
            guard let name = row[safe: 1]?.asText else { return nil }
            let hidden = row[safe: 6]?.asText.flatMap { Int($0) } ?? 0
            return hidden == 0 ? name : nil
        }


        // The indexes and triggers `DROP TABLE` takes with it; an auto-index has no `sql` and comes back with the table.
        // SQLite stores a trailing open comment as written, which would swallow the next statement of the script.
        let stored = try await execute("""
            SELECT type, name, sql FROM sqlite_master
            WHERE tbl_name = '\(literal)' AND type IN ('index', 'trigger') AND sql IS NOT NULL
            ORDER BY type, name
            """).rows.compactMap { row -> StoredObject? in
            guard let type = row[safe: 0]?.asText, let name = row[safe: 1]?.asText, let sql = row[safe: 2]?.asText
            else { return nil }
            return StoredObject(type: type, name: name, sql: sql)
        }
        guard !stored.contains(where: { SQLiteSQLScanner.endsOpen($0.sql) }) else { return nil }
        let dependents = stored.map { SQLiteSQLScanner.endsInLineComment($0.sql) ? $0.sql + "\n" : $0.sql }

        var highWaterMark: Int64?
        if createSQL.uppercased().contains("AUTOINCREMENT") {
            highWaterMark = try await execute("""
                SELECT seq FROM sqlite_sequence WHERE name = '\(literal)'
                """).rows.first?[safe: 0]?.asText.flatMap { Int64($0) }
        }

        let foreignKeysWereOn = (try await execute("PRAGMA foreign_keys")
            .rows.first?[safe: 0]?.asText).map { $0 == "1" || $0.lowercased() == "true" } ?? false

        let legacyAlterTableWasOn = (try await execute("PRAGMA legacy_alter_table")
            .rows.first?[safe: 0]?.asText).map { $0 == "1" || $0.lowercased() == "true" } ?? false

        var context = Context(
            parsed: parsed,
            copyableColumns: copyable,
            dependentObjectSQL: dependents,
            autoincrementHighWaterMark: highWaterMark,
            foreignKeysWereOn: foreignKeysWereOn,
            legacyAlterTableWasOn: legacyAlterTableWasOn,
            dependentValidationSQL: try await dependentValidationSQL(execute: execute)
        )
        context.stored = [StoredObject(type: "table", name: tableName, sql: createSQL)] + stored
        context.primaryKey = columns.compactMap { row in
            (row[safe: 5]?.asText.flatMap { Int($0) } ?? 0) > 0 ? row[safe: 1]?.asText : nil
        }
        (context.referencingTables, context.neededBy) = try await uses(of: tableName, execute: execute)
        for table in [tableName] + context.referencingTables where await !canCheckKeys(of: table, execute: execute) {
            context.uncheckableTables.insert(table)
        }
        return context
    }

    // EXPLAIN compiles the check, which is where it fails, and reads no rows.
    private static func canCheckKeys(
        of table: String,
        execute: (String) async throws -> PluginQueryResult
    ) async -> Bool {
        do {
            _ = try await execute("EXPLAIN " + foreignKeyCheckSQL(on: SQLiteTableDDL.quote(table)))
            return true
        } catch {
            return !error.localizedDescription.contains("foreign key mismatch")
        }
    }

    // The tables whose foreign keys point here, and everything a DROP TABLE would delete from or break while the keys
    // are on. Names are matched in the stored text, so a view that only uses the word counts too.
    private static func uses(
        of tableName: String,
        execute: (String) async throws -> PluginQueryResult
    ) async throws -> (referencing: [String], neededBy: [String]) {
        func isTable(_ name: String) -> Bool { name.lowercased() == tableName.lowercased() }
        let rows = try await execute("""
            SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY type, name
            """).rows
        var referencing: [String] = []
        var neededBy: [String] = []
        for row in rows {
            guard let type = row[safe: 0]?.asText, let name = row[safe: 1]?.asText,
                  let owner = row[safe: 2]?.asText, let sql = row[safe: 3]?.asText, !isTable(owner) else { continue }
            let tokens = SQLiteTokenizer.tokenize(sql)
            switch type {
            case "table":
                guard zip(tokens, tokens.dropFirst()).contains(where: { $0.keyword == "REFERENCES" && isTable($1.text) })
                else { continue }
                referencing.append(name)
                let keys = try await execute("PRAGMA foreign_key_list(\(SQLiteTableDDL.quote(name)))").rows
                let deletes = keys.contains { key in
                    guard let parent = key[safe: 2]?.asText, isTable(parent) else { return false }
                    return ["CASCADE", "SET NULL", "SET DEFAULT"].contains(key[safe: 6]?.asText?.uppercased())
                }
                if deletes { neededBy.append("table \(name)") }
            case "view", "trigger":
                if tokens.contains(where: { isTable($0.text) }) { neededBy.append("\(type) \(name)") }
            default:
                continue
            }
        }
        return (referencing, neededBy)
    }

    /// One statement per dependent object that compiles its body without running it.
    ///
    /// `EXPLAIN` prepares a statement and stops, so an object's SQL is checked against the table as
    /// it now stands and nothing runs. Measured on 3.54, this catches what neither `ALTER TABLE`
    /// nor `PRAGMA foreign_key_check` reports: a view declared with an explicit column list breaks
    /// on its count, and a trigger on *another* table that writes a positional row into this one
    /// breaks on its value count. Both commit silently otherwise.
    ///
    /// Each trigger is probed through the event it actually fires on. Issuing the same
    /// `INSERT`/`DELETE` pair per table is wrong in both directions: a view carrying only an
    /// `INSTEAD OF DELETE` trigger fails an `INSERT` probe with "cannot modify v because it is a
    /// view", which would block every drop on that schema, and an `AFTER UPDATE` trigger is never
    /// compiled at all.
    private static func dependentValidationSQL(
        execute: (String) async throws -> PluginQueryResult
    ) async throws -> [String] {
        let views = try await execute(
            "SELECT name FROM sqlite_master WHERE type = 'view' ORDER BY name"
        ).rows.compactMap { $0[safe: 0]?.asText }

        let triggers = try await execute(
            """
            SELECT tbl_name, sql FROM sqlite_master
            WHERE type = 'trigger' AND sql IS NOT NULL ORDER BY name
            """
        ).rows.compactMap { row -> (String, String)? in
            guard let table = row[safe: 0]?.asText, let sql = row[safe: 1]?.asText else { return nil }
            return (table, sql)
        }

        var probes = views.map { "EXPLAIN SELECT * FROM \(SQLiteTableDDL.quote($0))" }
        var seen = Set<String>()
        for (table, sql) in triggers {
            guard let probe = triggerProbe(forTable: table, sql: sql), seen.insert(probe).inserted else { continue }
            probes.append(probe)
        }
        return probes
    }

    /// The statement that compiles one trigger's body, or nil for a form this cannot probe.
    ///
    /// An `INSTEAD OF` trigger belongs to a view, which the view's own `SELECT` probe already
    /// compiles, so it needs nothing of its own.
    private static func triggerProbe(forTable table: String, sql: String) -> String? {
        let tokens = SQLiteTokenizer.tokenize(sql)
        guard let onIndex = tokens.firstIndex(where: { $0.keyword == "ON" }) else { return nil }
        let keywords = tokens[..<onIndex].map(\.keyword)
        guard !keywords.contains("INSTEAD") else { return nil }

        let quoted = SQLiteTableDDL.quote(table)
        if keywords.contains("DELETE") { return "EXPLAIN DELETE FROM \(quoted)" }
        if keywords.contains("INSERT") { return "EXPLAIN INSERT INTO \(quoted) DEFAULT VALUES" }
        guard keywords.contains("UPDATE") else { return nil }

        /// `UPDATE OF col` names the columns it watches, and updating one of them is what compiles
        /// the body. A bare `UPDATE` trigger fires on any column, so any assignment will do.
        guard let ofIndex = keywords.firstIndex(of: "OF"), ofIndex + 1 < onIndex else {
            return "EXPLAIN UPDATE \(quoted) SET rowid = rowid"
        }
        let column = SQLiteTableDDL.quote(tokens[ofIndex + 1].text)
        return "EXPLAIN UPDATE \(quoted) SET \(column) = \(column)"
    }

    /// A fingerprint of everything the rebuild reproduces, so a plan built before a review sheet
    /// opened can be checked against the database before it drops anything.
    static func schemaFingerprint(
        tableName: String,
        execute: (String) async throws -> PluginQueryResult
    ) async throws -> String {
        let literal = escapeLiteral(tableName)
        return try await execute("""
            SELECT group_concat(type || ':' || name || ':' || coalesce(sql, ''), '\u{1}')
            FROM (
              SELECT type, name, sql FROM sqlite_master
              WHERE tbl_name = '\(literal)' ORDER BY type, name
            )
            """).rows.first?[safe: 0]?.asText ?? ""
    }
}
