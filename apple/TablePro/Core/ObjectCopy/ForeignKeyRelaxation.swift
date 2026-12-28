//
//  ForeignKeyRelaxation.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit

// Writes with the target's foreign key checks off, where its driver can turn them off, and the count that replaces them.
internal enum ForeignKeyRelaxation {
    private static let logger = Logger(subsystem: "com.TablePro", category: "ForeignKeyRelaxation")

    // Parents already come first, but a cycle, a self reference whose child row comes first, or a
    // source row that already breaks a key is written only with the target's checks off.
    internal static func run<T>(
        on plugin: any PluginDatabaseDriver,
        when relaxes: Bool,
        _ body: (_ relaxed: Bool) async throws -> T
    ) async throws -> T {
        guard relaxes else { return try await body(false) }
        guard let scope = await open(on: plugin) else { return try await body(false) }
        do {
            let value = try await body(true)
            await close(scope, on: plugin)
            return value
        } catch {
            await close(scope, on: plugin)
            throw error
        }
    }

    // Nil where the driver cannot turn its checks off, or not now.
    internal static func open(on plugin: any PluginDatabaseDriver) async -> PluginSessionScope? {
        do {
            return try await plugin.openSessionScope(for: .relaxedForeignKeys)
        } catch {
            logger.warning("Writing with foreign key checks on: \(error.publicLogShape, privacy: .public)")
            return nil
        }
    }

    // Shielded like a rollback: the connection goes back to the pool after this lease.
    internal static func close(_ scope: PluginSessionScope, on plugin: any PluginDatabaseDriver) async {
        do {
            try await restore(scope, on: plugin)
        } catch {
            logger.error("Restoring foreign key checks failed: \(error.publicLogShape, privacy: .public)")
        }
    }

    fileprivate static func restore(_ scope: PluginSessionScope, on plugin: any PluginDatabaseDriver) async throws {
        try await TaskCancellationShield.run { try await plugin.closeSessionScope(scope) }
    }

    // Nil when the server answered something that is not a count.
    internal static func brokenRows(
        _ check: ObjectCopyKeyCheck, on driver: any PluginDatabaseDriver
    ) async throws -> Int? {
        try await driver.execute(query: check.sql).rows.first?.first?.asText.flatMap { Int($0) }
    }

    internal static func brokenKeyMessage(table: String, constraint: String) -> String {
        String(format: String(localized: "Rows in %1$@ break the foreign key %2$@."), table, constraint)
    }
}

internal struct BrokenForeignKeyError: LocalizedError, Equatable {
    internal let table: String
    internal let constraint: String

    internal var errorDescription: String? {
        ForeignKeyRelaxation.brokenKeyMessage(table: table, constraint: constraint)
    }
}

// Foreign key checks that are off while rows no order fits go in. What replaces them is `settle`, which counts the
// rows that break a key, since turning the checks back on checks nothing already written.
internal final class RelaxedForeignKeys: @unchecked Sendable {
    private static let logger = Logger(subsystem: "com.TablePro", category: "ForeignKeyRelaxation")

    private let driver: DatabaseDriver
    private let plugin: any PluginDatabaseDriver
    private let checks: [ForeignKeyCheck]
    private let scope = OSAllocatedUnfairLock<PluginSessionScope?>(initialState: nil)

    private init(checks: [ForeignKeyCheck], driver: DatabaseDriver, plugin: any PluginDatabaseDriver, scope: PluginSessionScope) {
        self.checks = checks
        self.driver = driver
        self.plugin = plugin
        self.scope.withLock { $0 = scope }
    }

    // Only while every key can be counted and holds already: rows that broke one before the run would read as the
    // run's. Nil leaves the checks on, and it throws where they could not be turned back on.
    internal static func open(
        _ checks: [ForeignKeyCheck],
        on driver: DatabaseDriver,
        isStopped: () -> Bool
    ) async throws -> RelaxedForeignKeys? {
        guard !checks.isEmpty, let plugin = driver.plugin,
              let scope = await ForeignKeyRelaxation.open(on: plugin) else { return nil }
        for key in checks {
            do {
                if !isStopped(), try await ForeignKeyRelaxation.brokenRows(key.check, on: plugin) == 0 { continue }
            } catch {
                logger.warning("Writing with foreign key checks on: \(error.publicLogShape, privacy: .public)")
            }
            try await ForeignKeyRelaxation.restore(scope, on: plugin)
            return nil
        }
        return RelaxedForeignKeys(checks: checks, driver: driver, plugin: plugin, scope: scope)
    }

    // Before the commit, which must not happen while the checks are still off for what comes next. Nothing is left to
    // count once they are back on.
    internal func settle(checkpoint: () throws -> Void = {}) async throws {
        guard scope.withLock({ $0 != nil }) else { return }
        // Counting a table the run filled can outlast the query timeout, which would take every row back.
        try await BulkReadTimeout.lifted(on: [driver]) {
            for key in checks {
                try checkpoint()
                guard try await ForeignKeyRelaxation.brokenRows(key.check, on: plugin) == 0 else {
                    throw BrokenForeignKeyError(table: key.table, constraint: key.check.constraint)
                }
            }
        }
        try await restore()
    }

    // Tries again after a `settle` that could not turn them back on.
    internal func close() async {
        do {
            try await restore()
        } catch {
            Self.logger.error("Restoring foreign key checks failed: \(error.publicLogShape, privacy: .public)")
        }
    }

    private func restore() async throws {
        guard let open = scope.withLock({ $0 }) else { return }
        try await ForeignKeyRelaxation.restore(open, on: plugin)
        scope.withLock { $0 = nil }
    }
}
