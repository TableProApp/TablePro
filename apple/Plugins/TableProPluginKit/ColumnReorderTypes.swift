//
//  ColumnReorderTypes.swift
//  TableProPluginKit
//

import Foundation

/// What running a column reorder costs, which is what decides whether the user is asked first.
///
/// The line is not how many statements there are. A positional `ALTER` and Oracle's
/// invisible/visible cycle both touch catalog rows alone, so they run on the drop the way every
/// other direct manipulation does. A rebuild copies every row into a new table and drops the
/// original, so it is presented for review and confirmed before anything runs.
public enum PluginColumnReorderCost: Sendable, Equatable {
    case metadataOnly
    case tableRebuild
}

/// A check a plan runs inside its transaction, whose answer decides whether the plan commits.
///
/// The difference from a statement is that the runner reads the result rather than only its
/// success. SQLite's `PRAGMA foreign_key_check` is the case this exists for: adding a foreign key
/// that the table's own rows already violate succeeds and commits, leaving a table whose data
/// breaks its own constraint, and the only way to catch that is to ask and then act on the answer.
public struct PluginPlanVerification: Sendable, Equatable {
    /// SQL returning one row per problem, and no rows when there is nothing wrong.
    public let sql: String

    /// What to tell the user when it returns rows, already localized by the driver that knows what
    /// the check means. Takes the number of rows as its one `%lld`.
    public let failureMessageFormat: String

    public init(sql: String, failureMessageFormat: String) {
        self.sql = sql
        self.failureMessageFormat = failureMessageFormat
    }
}

// `statements` holds no BEGIN or COMMIT, as whoever runs the plan opens the transaction. `scriptStatements` is the text
// for running it anywhere else, and brings its own.
public struct PluginColumnReorderPlan: Sendable, Equatable {
    /// The DDL, in order, to run inside that transaction.
    public let statements: [String]

    /// Run before the transaction opens, and after it closes. SQLite's `foreign_keys` pragma is the
    /// case: it is silently ignored inside a transaction, so it cannot travel with the rest.
    public let prologue: [String]
    public let epilogue: [String]

    /// Undoes what has already run, for an engine that commits each DDL statement on its own and so
    /// has no transaction to roll back. Oracle's invisible/visible cycle is the case: a cycle whose
    /// second half fails leaves a column hidden, and only a compensating statement brings it back.
    public let compensation: [String]

    /// Whether the statements need a transaction around them at all. False for a plan whose
    /// statements each stand alone, where opening one would only widen the window.
    public let isTransactional: Bool

    public let cost: PluginColumnReorderCost

    /// What the plan does not carry over, phrased for the user and shown before a rebuild runs.
    /// A rebuild reproduces the table from what the server will describe, so anything the server
    /// does not describe is named here rather than lost quietly.
    public let caveats: [String]

    /// Checks to run inside the transaction, after the statements and before the commit. Any one of
    /// them returning a row rolls the plan back.
    ///
    /// A check that raises rather than returning rows fails the plan the way any statement would,
    /// which is how SQLite reports a foreign key whose parent columns are not a primary key or a
    /// unique index.
    public let verifications: [PluginPlanVerification]

    /// Whether TablePro may run this itself.
    ///
    /// False where the engine's catalog cannot describe enough of a table to reproduce it, or where
    /// the transport cannot hold a transaction across the statements, so the script is handed over
    /// for the user to read and run instead of sitting behind a button that would report success
    /// over a lost grant or a half-applied rebuild.
    public let isRunnable: Bool

    internal let rebuildScript: SQLiteRebuildScript?

    public init(
        statements: [String],
        prologue: [String] = [],
        epilogue: [String] = [],
        compensation: [String] = [],
        isTransactional: Bool = false,
        cost: PluginColumnReorderCost,
        caveats: [String] = [],
        isRunnable: Bool = true,
        verifications: [PluginPlanVerification]
    ) {
        self.init(
            statements: statements,
            prologue: prologue,
            epilogue: epilogue,
            compensation: compensation,
            isTransactional: isTransactional,
            cost: cost,
            caveats: caveats,
            isRunnable: isRunnable,
            verifications: verifications,
            rebuildScript: nil
        )
    }

    internal init(
        statements: [String],
        prologue: [String],
        epilogue: [String],
        compensation: [String],
        isTransactional: Bool,
        cost: PluginColumnReorderCost,
        caveats: [String],
        isRunnable: Bool,
        verifications: [PluginPlanVerification],
        rebuildScript: SQLiteRebuildScript?
    ) {
        self.statements = statements
        self.prologue = prologue
        self.epilogue = epilogue
        self.compensation = compensation
        self.isTransactional = isTransactional
        self.cost = cost
        self.caveats = caveats
        self.isRunnable = isRunnable
        self.verifications = verifications
        self.rebuildScript = rebuildScript
    }

    /// The initializer as it shipped before plans could carry checks.
    ///
    /// Kept at its exact original signature because its mangled symbol is what every plugin built
    /// against an earlier PluginKit calls. Adding the parameter to it instead would replace that
    /// symbol and stop all of them loading, which is how 0.49.0 shipped a `PluginQueryResult` init
    /// that took every registry plugin down. `@_disfavoredOverload` keeps new code resolving to the
    /// full initializer above while the old symbol stays where those binaries expect it.
    @_disfavoredOverload
    public init(
        statements: [String],
        prologue: [String] = [],
        epilogue: [String] = [],
        compensation: [String] = [],
        isTransactional: Bool = false,
        cost: PluginColumnReorderCost,
        caveats: [String] = [],
        isRunnable: Bool = true
    ) {
        self.init(
            statements: statements,
            prologue: prologue,
            epilogue: epilogue,
            compensation: compensation,
            isTransactional: isTransactional,
            cost: cost,
            caveats: caveats,
            isRunnable: isRunnable,
            verifications: []
        )
    }

    // A tool that carries on after an error would follow a failed copy with the DROP TABLE, so the text has to hold
    // without the app around it.
    public var scriptStatements: [String] {
        if let rebuildScript { return rebuildScript.statements(of: self) }
        let checked = statements + verifications.map(\.sql)
        return prologue + (isTransactional ? ["BEGIN"] + checked + ["COMMIT"] : checked) + epilogue
    }
}

/// Turns a wanted column order into the moves an engine's positional primitive can actually make.
///
/// Kept here rather than in each driver because the arithmetic is the same everywhere and getting
/// it wrong is silent: a plan that produces the wrong order still runs and still reports success.
public enum PluginColumnReorderPlanner {
    public struct Move: Sendable, Equatable {
        public let column: String
        /// The column this one follows once the move has run. Nil places it first.
        public let afterColumn: String?

        public init(column: String, afterColumn: String?) {
            self.column = column
            self.afterColumn = afterColumn
        }
    }

    /// The fewest `FIRST` / `AFTER` moves that turn `currentOrder` into `desiredOrder`.
    ///
    /// A column that is not moved keeps its position relative to the others that are not moved, so
    /// the largest set worth leaving alone is the longest subsequence common to both orders, and
    /// everything outside it has to move exactly once. Walking the wanted order and fixing each
    /// position that disagrees looks equivalent and is not: dragging a column down one place makes
    /// every column it passed disagree, so it emits one statement per column passed instead of one
    /// for the column the user actually dragged.
    ///
    /// Each move is anchored on the column that precedes it in the wanted order, which by then is
    /// already in its final position, whether it was moved or left alone.
    ///
    /// Empty when the two orders are not permutations of each other, which is the only shape this
    /// can be asked for that has no answer.
    public static func moves(from currentOrder: [String], to desiredOrder: [String]) -> [Move] {
        guard isPermutation(currentOrder, desiredOrder) else { return [] }
        let stationary = longestCommonSubsequence(currentOrder, desiredOrder)
        return desiredOrder.enumerated()
            .filter { !stationary.contains($0.element) }
            .map { Move(column: $0.element, afterColumn: $0.offset == 0 ? nil : desiredOrder[$0.offset - 1]) }
    }

    private static func longestCommonSubsequence(_ lhs: [String], _ rhs: [String]) -> Set<String> {
        var lengths = Array(repeating: Array(repeating: 0, count: rhs.count + 1), count: lhs.count + 1)
        for i in stride(from: lhs.count - 1, through: 0, by: -1) {
            for j in stride(from: rhs.count - 1, through: 0, by: -1) {
                lengths[i][j] = lhs[i] == rhs[j]
                    ? lengths[i + 1][j + 1] + 1
                    : max(lengths[i + 1][j], lengths[i][j + 1])
            }
        }

        var common: Set<String> = []
        var i = 0
        var j = 0
        while i < lhs.count, j < rhs.count {
            if lhs[i] == rhs[j] {
                common.insert(lhs[i])
                i += 1
                j += 1
            } else if lengths[i + 1][j] >= lengths[i][j + 1] {
                i += 1
            } else {
                j += 1
            }
        }
        return common
    }

    /// The columns to send to the end, in order, for an engine whose only positional primitive
    /// appends. Oracle's invisible/visible cycle is the case: it moves a column to the end and
    /// nothing else, so any order is reachable by appending the right suffix in the right order.
    ///
    /// The columns left alone have to be a prefix of the wanted order and keep their current
    /// relative order, so the longest such prefix is exactly the set worth not touching.
    public static func appendCycle(from currentOrder: [String], to desiredOrder: [String]) -> [String] {
        guard isPermutation(currentOrder, desiredOrder) else { return [] }
        var kept = 0
        var cursor = currentOrder.startIndex
        for name in desiredOrder {
            guard let found = currentOrder[cursor...].firstIndex(of: name) else { break }
            cursor = currentOrder.index(after: found)
            kept += 1
        }
        return Array(desiredOrder.dropFirst(kept))
    }

    private static func isPermutation(_ lhs: [String], _ rhs: [String]) -> Bool {
        lhs.count == rhs.count && lhs.sorted() == rhs.sorted()
    }
}
