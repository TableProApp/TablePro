//
//  PluginColumnReorderPlan+Script.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// What the same save runs after a rebuild, in its transaction: an index is an object of its own.
internal struct RebuildAddition: Equatable, Sendable {
    var statements: [String] = []
    var indexes: [String] = []
}

internal extension PluginColumnReorderPlan {
    // `added` goes ahead of the statements that undo an unfinished rebuild, so it is undone with it, and each has
    // a SAVEPOINT as the rebuild's own statements do, since SQLite may have rolled back by itself.
    func scriptStatements(adding added: RebuildAddition) -> [String] {
        var script = scriptStatements
        guard isRunnable else {
            return script + added.statements.map {
                $0.split(whereSeparator: \.isNewline).map { "-- \($0)" }.joined(separator: "\n")
            }
        }
        if let check = script.lastIndex(where: { $0.hasPrefix("CREATE TABLE IF NOT EXISTS temp.") }) {
            let statements = added.statements.flatMap { ["SAVEPOINT tablepro_rebuild", $0] }
            script.insert(contentsOf: statements + added.undoneWithoutItsIndexes, at: check)
        } else {
            script.insert(contentsOf: added.statements, at: script.lastIndex(of: "COMMIT") ?? script.endIndex)
        }
        return script
    }
}

private extension RebuildAddition {
    // Adds no row where the indexes are there, as the rebuild counts its own.
    var undoneWithoutItsIndexes: [String] {
        guard !indexes.isEmpty else { return [] }
        let names = indexes.map { "'\($0.replacingOccurrences(of: "'", with: "''", options: .literal))'" }.joined(separator: ", ")
        return ["""
            INSERT OR ROLLBACK INTO temp.tablepro_rebuild_check SELECT 0, 1 \
            WHERE (SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name IN (\(names))) < \(indexes.count)
            """]
    }
}
