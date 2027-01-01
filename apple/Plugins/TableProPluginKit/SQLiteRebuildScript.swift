//
//  SQLiteRebuildScript.swift
//  TableProPluginKit
//

import Foundation

// A rebuild as text to run elsewhere. The app stops at the first error and rolls back, but a tool can carry on, and a
// failed copy is then followed by the DROP TABLE. So each step notes what it found and what it should have found, the
// notes take only a pair that matches, and the last statement before COMMIT rolls back unless every note is there. It
// reads the notes alone, as a statement that names a table that was never made doesn't run.
// On an interrupt or a disk error SQLite rolls back by itself and the rest runs outside a transaction. The notes are
// made before BEGIN, so they outlive that, and the SAVEPOINT before each statement opens a transaction again. They go too
// when someone had a transaction open before, so the table is made again for the last statement to find it empty.
// Keep it in step with `core/crates/core/src/ddl/rebuild_script.rs`.
internal struct SQLiteRebuildScript: Sendable, Equatable {
    struct Note: Sendable, Equatable {
        let statement: Int
        let sql: String
    }

    // Whether a transaction lasts from one statement to the next. Where it doesn't, nothing takes a DROP TABLE back.
    let keepsTransaction: Bool
    let createIndex: Int
    let copyIndex: Int
    let dropIndex: Int
    let nameTaken: String
    let unchanged: String?
    // Left out of the steps for a server: D1 refuses to read the keys of every table at once.
    let sameKeys: String?
    let rows: String
    let notes: [Note]
    // The tables whose foreign keys the change can break, its own first, or none where it leaves them alone.
    let keyTables: [String]
    // A new key may break as many rows as an old one did, so the counts only compare where the keys stay.
    let keepsKeys: Bool
    // What a DROP TABLE would delete from or break, where the foreign keys can't be turned off.
    let neededBy: [String]

    private static let table = "temp.tablepro_rebuild_check"
    private static let columns = """
        (
          found INTEGER NOT NULL,
          expected INTEGER NOT NULL,
          CONSTRAINT everything_was_undone CHECK (found = expected)
        )
        """

    func statements(of plan: PluginColumnReorderPlan) -> [String] {
        guard keepsTransaction else { return steps(of: plan) }

        var noteCount = 0
        func note(_ sql: String) -> String {
            noteCount += 1
            return "INSERT INTO \(Self.table) \(sql)"
        }

        var script = [
            "DROP TABLE IF EXISTS \(Self.table)",
            "CREATE TABLE \(Self.table) \(Self.columns)",
            note(nameTaken)
        ]
        script += plan.prologue
        script.append("BEGIN")
        // The pragma does nothing in a transaction that was already open, and DROP TABLE then empties other tables.
        script.append(note("SELECT foreign_keys, 0 FROM pragma_foreign_keys"))
        var brokenBefore: [String: Int] = [:]
        for table in keyTables where keepsKeys || table != keyTables.first {
            script.append(note("SELECT n, n FROM (SELECT \(Self.brokenRows(in: table)) AS n)"))
            brokenBefore[table] = noteCount
        }
        script += [unchanged, sameKeys].compactMap { $0 }.map(note)
        for (index, sql) in plan.statements.enumerated() {
            script += ["SAVEPOINT tablepro_rebuild", sql]
            if index == copyIndex { script.append(note(rows)) }
            script += notes.filter { $0.statement == index }.map { note($0.sql) }
        }
        script += plan.verifications.map(\.sql)
        for table in keyTables {
            let now = Self.brokenRows(in: table)
            guard let before = brokenBefore[table] else {
                script.append(note("SELECT \(now), 0"))
                continue
            }
            script.append(note("SELECT max(0, \(now) - (SELECT found FROM \(Self.table) WHERE rowid = \(before))), 0"))
        }
        script.append("CREATE TABLE IF NOT EXISTS \(Self.table) \(Self.columns)")
        script.append("INSERT OR ROLLBACK INTO \(Self.table) SELECT count(*), \(noteCount) FROM \(Self.table)")
        script.append("COMMIT")
        script += plan.epilogue
        script.append("DROP TABLE \(Self.table)")

        let restored = plan.epilogue.joined(separator: " and ")
        return Self.headed(
            """
            -- Run this with no transaction open, and stop at the first error. In sqlite3, run .bail on first.
            -- After an error before COMMIT, run ROLLBACK and then \(restored). Nothing has changed then.
            """,
            script
        )
    }

    // The pragmas are left out: each request has its own, so they wouldn't reach the statement they are for.
    private func steps(of plan: PluginColumnReorderPlan) -> [String] {
        let all = plan.statements + plan.verifications.map(\.sql)
        let left = all[dropIndex...].filter { !$0.hasPrefix("PRAGMA legacy_alter_table") }
        let filled = Array(all[createIndex...copyIndex])
        guard neededBy.isEmpty else {
            return [
                """
                -- Other tables, views or triggers need this table, so it can't be changed safely by hand on this server:
                -- \(neededBy.joined(separator: ", "))
                -- These are the statements, to read:
                \((filled + left).map { Self.dashed($0) }.joined(separator: "\n"))
                """
            ]
        }
        let remaining = Self.headed(
            """
            -- Go on only if the counts in each row are the same. What follows deletes the table with its rows,
            -- and can delete rows of other tables that point at it. Remove the dashes to run it.
            """,
            left.map(Self.dashed)
        )
        return Self.headed(
            """
            -- Run these one at a time and stop at the first error.
            -- This server may not keep a transaction open between statements, so nothing undoes them.
            """,
            // A copy that an earlier run left behind would have the right number of rows too.
            [unchanged, nameTaken].compactMap { $0 } + filled + [rows] + remaining
        )
    }

    static func names(_ names: [String], without temporary: String? = nil) -> String {
        let list = names.map(literal).joined(separator: ", ")
        let left = temporary.map { " - (SELECT count(*) FROM sqlite_master WHERE name = \(literal($0)))" } ?? ""
        return "SELECT (SELECT count(*) FROM sqlite_master WHERE type || ' ' || name IN (\(list)))\(left), \(names.count)"
    }

    static func columns(_ names: [String], of table: String) -> String {
        let columns = "pragma_table_xinfo(\(literal(table)))"
        let list = names.map(literal).joined(separator: ", ")
        return "SELECT (SELECT count(*) FROM \(columns) WHERE name IN (\(list))) "
            + "+ (SELECT count(*) FROM \(columns)), \(names.count * 2)"
    }

    static func literal(_ value: String) -> String {
        PluginSQLQuoting.stringLiteral(value)
    }

    private static func headed(_ head: String, _ script: [String]) -> [String] {
        guard let first = script.first else { return [] }
        return ["\(head)\n\(first)"] + script.dropFirst()
    }

    // Each ends in its semicolon, which would otherwise be in a comment once the dashes are gone.
    private static func dashed(_ sql: String) -> String {
        let ended = sql + (SQLiteSQLScanner.endsInLineComment(sql) ? "\n;" : ";")
        return ended.split(whereSeparator: \.isNewline).map { "-- \($0)" }.joined(separator: "\n")
    }

    private static func brokenRows(in table: String) -> String {
        "(SELECT count(*) FROM sqlite_master m, pragma_foreign_key_check(m.name, 'main') b "
            + "WHERE m.type = 'table' AND m.name = \(literal(table)) COLLATE NOCASE)"
    }
}
