//
//  DataWritePlan.swift
//  TablePro
//
//  What one press of Save is about to do, as an object.
//
//  The save path used to hand the executor a flat array of statements with the foreign-key
//  toggles, the row edits and the TRUNCATEs all mixed together and nothing saying which was
//  which. That array could not answer the three questions the app needs: how many rows should
//  this touch, which part of it can be undone afterwards, and what would a person read if we
//  showed it to them. A plan answers all three because it keeps the row that produced each
//  statement attached to it.
//

import Foundation
import TableProPluginKit

enum RowWriteKind: String, Codable, Sendable, Equatable {
    case insert
    case update
    case delete

    // What taking this write back is: an insert becomes a delete, a delete becomes an insert, and
    // an update stays an update with its two images the other way round.
    var inverted: RowWriteKind {
        switch self {
        case .insert: return .delete
        case .delete: return .insert
        case .update: return .update
        }
    }
}

// Where a row lives, independently of the tab that was showing it.
struct DataWriteTarget: Codable, Sendable, Hashable {
    let database: String
    let schema: String?
    let table: String

    var qualifiedName: String {
        guard let schema, !schema.isEmpty else { return table }
        return "\(schema).\(table)"
    }
}

// One row the save is about to write, with everything a later rewind would need.
struct RowWriteOperation: Codable, Sendable, Equatable {
    let kind: RowWriteKind
    let target: DataWriteTarget
    let columns: [String]
    let primaryKeyColumns: [String]
    // The row as it stood before the write. Absent for an insert, which had no before.
    let preImage: [PluginCellValue]?
    // The row as it should stand after the write. Absent for a delete, which has no after.
    var postImage: [PluginCellValue]?
    // The columns this write actually set. A rewind compares only these, so a trigger touching
    // some other column does not read as a conflict.
    let writtenColumns: [String]
    // Why this row cannot be rewound, or nil when it can.
    var refusal: RewindRefusal?
    // The columns the row had no field for before the write, on an engine that tells a missing
    // field from NULL. Nil in a record saved before that was captured.
    var preImageAbsentColumns: Set<Int>?
    // The same for the row as the write left it.
    var postImageAbsentColumns: Set<Int>?
    // What the driver found the row by when it was read, for an update or a delete. A rewind writes to that row and
    // no other. Nil in a record saved before it was kept, and on an engine that keeps none.
    var rowLocator: String?
    // Where the row's first write ran in the save. Nil in a record saved before it was kept, which runs by list order.
    var order: Int?
    // Only for an update written in two or more steps. An older build ignores it and rewinds the net images.
    var steps: [RowWriteStep]?
    // By column index, the types the pre-image's values held where the column names none; see
    // `PluginQueryResult.valueTypes`. Nil in a record saved before they were kept.
    var valueTypes: [Int: String]?

    var isReversible: Bool { refusal == nil }

    // The fields to leave missing when the row is put back as it was before the write.
    //
    // A record saved before absence was captured holds NULL for both, and the app of that time
    // put every NULL back as a missing field, so that is what it still means.
    var absentColumnsBeforeWrite: Set<Int> {
        preImageAbsentColumns ?? Self.nullColumns(of: preImage)
    }

    var absentColumnsAfterWrite: Set<Int> {
        postImageAbsentColumns ?? Self.nullColumns(of: postImage)
    }

    private static func nullColumns(of image: [PluginCellValue]?) -> Set<Int> {
        guard let image else { return [] }
        return Set(image.indices.filter { image[$0].isNull })
    }

    // The row as each step left it, applying the steps to the pre-image in turn.
    func stepImages() -> [RowWriteStepImage]? {
        guard let steps, var row = preImage else { return nil }
        var absent = absentColumnsBeforeWrite
        return steps.map { step in
            for (offset, column) in step.columns.enumerated() {
                if row.indices.contains(column), step.after.indices.contains(offset) {
                    row[column] = step.after[offset]
                }
                if step.afterAbsent.contains(column) {
                    absent.insert(column)
                } else {
                    absent.remove(column)
                }
            }
            return RowWriteStepImage(step: step, after: row, absentAfter: absent)
        }
    }
}

// `before` and `after` line up with `columns`, which are indices into the operation's columns.
struct RowWriteStep: Codable, Sendable, Equatable {
    let order: Int
    let columns: [Int]
    let before: [PluginCellValue]
    let after: [PluginCellValue]
    let beforeAbsent: Set<Int>
    let afterAbsent: Set<Int>

    init(
        order: Int,
        columns: [Int],
        before: [PluginCellValue],
        after: [PluginCellValue],
        beforeAbsent: Set<Int> = [],
        afterAbsent: Set<Int> = []
    ) {
        self.order = order
        self.columns = columns
        self.before = before
        self.after = after
        self.beforeAbsent = beforeAbsent
        self.afterAbsent = afterAbsent
    }

    init(_ step: RowChange) {
        self.init(
            order: step.sequence,
            columns: step.cellChanges.map(\.columnIndex),
            before: step.cellChanges.map(\.oldValue),
            after: step.cellChanges.map(\.newValue),
            beforeAbsent: Set(step.cellChanges.filter(\.oldIsAbsent).map(\.columnIndex)),
            afterAbsent: Set(step.cellChanges.filter(\.newIsAbsent).map(\.columnIndex))
        )
    }

    var inverted: RowWriteStep {
        RowWriteStep(
            order: order, columns: columns, before: after, after: before,
            beforeAbsent: afterAbsent, afterAbsent: beforeAbsent
        )
    }

    func reordered(_ order: Int) -> RowWriteStep {
        RowWriteStep(
            order: order, columns: columns, before: before, after: after,
            beforeAbsent: beforeAbsent, afterAbsent: afterAbsent
        )
    }
}

struct RowWriteStepImage {
    let step: RowWriteStep
    let after: [PluginCellValue]
    let absentAfter: Set<Int>
}

// A driver's `PluginRowLookup`, bound for the executor.
struct RowLookup: Sendable {
    let query: ParameterizedStatement
    let rowCount: Int
    let pinsRows: Bool
    let check: ParameterizedStatement?
    // By position in the query's columns: what the one row found must still hold, or another writer changed it.
    let heldValues: [Int: PluginCellValue]
    // The columns' types, when `heldValues` were read by a table tab.
    var heldTypeNames: [String] = []

    init(
        query: ParameterizedStatement,
        rowCount: Int,
        pinsRows: Bool,
        check: ParameterizedStatement? = nil,
        heldValues: [Int: PluginCellValue] = [:]
    ) {
        self.query = query
        self.rowCount = rowCount
        self.pinsRows = pinsRows
        self.check = check
        self.heldValues = heldValues
    }

    init(_ lookup: PluginRowLookup) {
        self.init(
            query: ParameterizedStatement(sql: lookup.query, parameters: lookup.parameters.map(\.asAny)),
            rowCount: lookup.rowCount,
            pinsRows: lookup.pinsRows,
            check: lookup.check.map {
                ParameterizedStatement(sql: $0, parameters: lookup.checkParameters.map(\.asAny))
            }
        )
    }
}

// One change as the save writes it: a step of a row edited in several, and the values of a new row as they are sent.
struct RowWriteSource: Sendable, Equatable {
    let change: RowChange
    // Nil for an update or a delete, and for a new row written from its edited cells alone.
    let insertedValues: [PluginCellValue]?
}

// The table the rows of a plan belong to, in the order its change set holds the columns.
struct RowWriteTable: Sendable, Equatable {
    let target: DataWriteTarget
    let columns: [String]
    let primaryKeyColumns: [String]
}

// One statement, and how many rows it is allowed to touch.
struct DataWriteStep: Sendable {
    enum Kind: Sendable, Equatable {
        case rowWrite
        case tableOperation
        case foreignKeyToggle
    }

    let kind: Kind
    let statement: ParameterizedStatement
    // The most rows this statement may legitimately touch, or nil when the engine's count for it
    // carries no meaning: DDL, a session setting, or a statement a plugin wrote itself for a table
    // with a primary key without saying how many rows it matches.
    let expectedRowCount: Int?
    let tableName: String?
    // Whether this statement finds its rows by matching every column, because the table declares no
    // primary key. Such a match can silently find nothing, so unlike a keyed write it is held to
    // the count it expected rather than only to an upper bound.
    let matchesRowsWithoutKey: Bool
    // The statement refuses a SQLite key that matches more than one row, so a short count is a failed save.
    let refusesSharedKey: Bool
    let rowKind: RowWriteKind?
    // Finds the statement's rows right before it runs, for a driver whose engine has no key that names one row.
    let lookup: RowLookup?
    // The driver vouched for `expectedRowCount` as the rows the statement matches, whatever engine it runs on.
    let countsMatchedRows: Bool
    // The changes this statement writes, kept from its build so Review Changes never pairs a row with other SQL.
    let rows: [RowWriteSource]

    init(
        kind: Kind,
        statement: ParameterizedStatement,
        expectedRowCount: Int? = nil,
        tableName: String? = nil,
        matchesRowsWithoutKey: Bool = false,
        refusesSharedKey: Bool = false,
        rowKind: RowWriteKind? = nil,
        lookup: RowLookup? = nil,
        countsMatchedRows: Bool = false,
        rows: [RowWriteSource] = []
    ) {
        self.kind = kind
        self.statement = statement
        self.expectedRowCount = expectedRowCount
        self.tableName = tableName
        self.matchesRowsWithoutKey = matchesRowsWithoutKey
        self.refusesSharedKey = refusesSharedKey
        self.rowKind = rowKind
        self.lookup = lookup
        self.countsMatchedRows = countsMatchedRows
        self.rows = rows
    }
}

extension DataWriteStep {
    static func rowWrites(
        _ statements: RowWriteStatements,
        tableName: String,
        primaryKeyColumns: [String]
    ) -> [DataWriteStep] {
        switch statements {
        case .counted(let attributed):
            return attributed.map {
                DataWriteStep(
                    kind: .rowWrite,
                    statement: $0.statement,
                    expectedRowCount: $0.rowCount,
                    tableName: tableName,
                    matchesRowsWithoutKey: primaryKeyColumns.isEmpty && $0.kind != .insert,
                    refusesSharedKey: $0.refusesSharedKey,
                    rowKind: $0.kind,
                    rows: $0.rows
                )
            }
        case .driverWritten(let statements):
            return statements.map {
                DataWriteStep(
                    kind: .rowWrite,
                    statement: $0.statement,
                    // The lowest: a driver's count never loosens the one row the host holds a statement to.
                    expectedRowCount: [$0.matchedRowCount, $0.keylessRowCount, $0.keyedRowCount].compactMap { $0 }.min(),
                    tableName: tableName,
                    matchesRowsWithoutKey: $0.keylessRowCount != nil,
                    rowKind: $0.kind,
                    lookup: $0.lookup,
                    countsMatchedRows: $0.matchedRowCount != nil,
                    rows: $0.rows
                )
            }
        }
    }
}

// The statements a change set produces, beside the record of the rows behind them.
struct RowWriteBuild: Sendable {
    let steps: [DataWriteStep]
    let operations: [RowWriteOperation]
    let table: RowWriteTable
}

struct DataWritePlan: Sendable {
    let scope: DatabaseScope
    let databaseType: DatabaseType
    let steps: [DataWriteStep]
    // The rows this plan writes, in the order the user changed them. Built from the change set
    // rather than from the statements, so it is complete even for a driver that writes its own.
    let rowOperations: [RowWriteOperation]
    // Statements that must run before the transaction opens, never inside it.
    //
    // SQLite, libSQL and Cloudflare D1 disable foreign keys with `PRAGMA foreign_keys = OFF`,
    // which SQLite documents as a no-op inside a transaction. Run there, "Ignore foreign key
    // checks" silently does nothing. MySQL's session variable would work either side, so outside
    // is the placement that is correct for every engine rather than most of them.
    let prologue: [String]

    // Statements that must run after the transaction, never inside it. They run on the way out of
    // both a commit and a rollback, because leaving foreign keys disabled is worse than the
    // failure that got there.
    let epilogue: [String]

    // Whether the steps depend on the prologue having run. Turning foreign keys off is a courtesy a failure can skip;
    // SQL Server's `IDENTITY_INSERT` is not, since every restoring INSERT then fails, so the run stops first.
    let prologueIsRequired: Bool

    // Rows written through a view land in its table, which cascade preview, rewind and other tabs reason about.
    var viewTarget: PluginViewWriteTarget?

    // Nil when the plan writes no rows.
    var rowTable: RowWriteTable?

    // The types of the columns the rows were read with, a view's own where they are written through one.
    var columnTypeNames: [String: String] = [:]

    // Runs inside the transaction, before the first step.
    var valueTypeReads: ValueTypeReads?

    // The session's literal rules for the shown values; the MySQL family is shown in its own set instead.
    var sessionLexicalState: PluginSessionLexicalState?

    // Nil when nothing is kept for a restore.
    var storedRowRead: StoredRowRead?

    init(
        scope: DatabaseScope,
        databaseType: DatabaseType,
        steps: [DataWriteStep],
        rowOperations: [RowWriteOperation] = [],
        prologue: [String] = [],
        epilogue: [String] = [],
        prologueIsRequired: Bool = false
    ) {
        self.scope = scope
        self.databaseType = databaseType
        self.steps = steps
        self.rowOperations = rowOperations
        self.prologue = prologue
        self.epilogue = epilogue
        self.prologueIsRequired = prologueIsRequired
    }

    var statements: [ParameterizedStatement] {
        (prologue + epilogue).isEmpty
            ? steps.map(\.statement)
            : prologue.map { ParameterizedStatement(sql: $0, parameters: []) }
                + steps.map(\.statement)
                + epilogue.map { ParameterizedStatement(sql: $0, parameters: []) }
    }

    var containsTableOperation: Bool {
        steps.contains { $0.kind == .tableOperation }
    }

    var isEmpty: Bool {
        steps.allSatisfy { $0.statement.sql.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
            && prologue.isEmpty
    }

    // What the Review Changes sheet, the Safe Mode confirmation and the authorization gate show: `WHERE "id" = ?`
    // names no row at all.
    var displayStatements: [String] {
        prologue + stepDisplayStatements.flatMap { $0 } + epilogue
    }

    // One entry per step, which is what lets Review Changes show a row beside its own statements.
    var stepDisplayStatements: [[String]] {
        steps.map { SQLParameterInliner.inline($0, databaseType: databaseType, session: sessionLexicalState) }
    }

    var displaySQL: String {
        displayStatements.joined(separator: "\n")
    }
}

extension DataWritePlan {
    // Nil when the view's table lives in another database, which the cascade preview cannot follow.
    var cascadeScope: DatabaseScope? {
        guard let base = viewTarget?.baseTable else { return scope }
        guard base.database == nil || base.database == scope.database else { return nil }
        return DatabaseScope(
            connectionId: scope.connectionId,
            database: scope.database,
            schema: base.schema ?? scope.schema
        )
    }
}

extension RowWriteOperation {
    // SQL Server text read with U+FFFD can name another row and match a row it differs from, and written back it
    // replaces the byte the server could not read.
    func holdsUnreadableText(databaseType: DatabaseType) -> Bool {
        guard RowMatchPolicy.readsUnreadableTextAsReplacement(databaseType) else { return false }
        let used = columnsRewindReads
        return [preImage, postImage].contains { image in
            guard let image else { return false }
            return image.indices.contains { index in
                used?.contains(index) != false
                    && RowMatchPolicy.holdsUnreadableText(image[index], databaseType: databaseType)
            }
        }
    }

    // A restore writes a value from its text, so a sql_variant integer would come back as a string, and a key the
    // integer 1 is read as the same text as the key N'1'.
    func lacksValueType(databaseType: DatabaseType, columnTypeNames: [String: String]?) -> Bool {
        guard let columnTypeNames else { return false }
        let typed = typedColumns(databaseType: databaseType, columnTypeNames: columnTypeNames)
        guard !typed.isEmpty else { return false }
        if primaryKeyColumns.contains(where: { columns.firstIndex(of: $0).map(typed.contains) == true }) { return true }
        // Only the first step's old value was read.
        let writtenTwice = (steps ?? []).flatMap(\.columns).reduce(into: [Int: Int]()) { $0[$1, default: 0] += 1 }
        if typed.contains(where: { writtenTwice[$0, default: 0] > 1 }) { return true }
        return valuesToRestore(in: typed).contains { valueTypes?[$0] == nil }
    }

    // The columns among `typed` that a rewind writes a value back into, so it needs the type that value held.
    func valuesToRestore(in typed: Set<Int>) -> Set<Int> {
        guard kind != .insert, let preImage else { return [] }
        let written = Set(writtenColumns.compactMap { columns.firstIndex(of: $0) })
        return typed.intersection(written).filter { preImage.indices.contains($0) && !preImage[$0].isNull }
    }

    func typedColumns(databaseType: DatabaseType, columnTypeNames: [String: String]) -> Set<Int> {
        Set(columns.indices.filter {
            PluginMetadataRegistry.shared.holdsTypedValues(
                typeName: columnTypeNames[columns[$0]], databaseType: databaseType
            )
        })
    }

    // An edit that keeps its key is rewound by that key over the columns it wrote; nil is the whole row.
    private var columnsRewindReads: Set<Int>? {
        guard kind == .update, let preImage, let postImage else { return nil }
        let keys = primaryKeyColumns.compactMap { columns.firstIndex(of: $0) }
        guard !keys.isEmpty, keys.count == primaryKeyColumns.count, keys.allSatisfy({
            preImage.indices.contains($0) && postImage.indices.contains($0) && preImage[$0] == postImage[$0]
        }) else { return nil }
        return Set(keys + writtenColumns.compactMap { columns.firstIndex(of: $0) })
    }
}
