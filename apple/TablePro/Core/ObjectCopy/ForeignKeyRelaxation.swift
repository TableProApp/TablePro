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
        let opened: PluginSessionScope?
        do {
            opened = try await plugin.openSessionScope(for: .relaxedForeignKeys)
        } catch {
            logger.warning("Copying with foreign key checks on: \(error.publicLogShape, privacy: .public)")
            opened = nil
        }
        guard let scope = opened else { return try await body(false) }
        // Shielded like a rollback: the connection goes back to the pool after this lease.
        func close() async {
            do {
                try await TaskCancellationShield.run { try await plugin.closeSessionScope(scope) }
            } catch {
                logger.error("Restoring foreign key checks failed: \(error.publicLogShape, privacy: .public)")
            }
        }
        do {
            let value = try await body(true)
            await close()
            return value
        } catch {
            await close()
            throw error
        }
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
