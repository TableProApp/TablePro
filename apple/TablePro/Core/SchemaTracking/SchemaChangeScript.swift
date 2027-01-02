//
//  SchemaChangeScript.swift
//  TablePro
//

import Foundation
import TableProPluginKit

/// A Structure save composed for one table: the statements that run, in order, the operations
/// they carry out, and the driver's review they were composed with. The driver is asked about the
/// operations and that review once more just before the first statement runs.
struct SchemaChangeScript: Sendable {
    let tableName: String
    let statements: [SchemaStatement]
    let operations: [PluginSchemaOperation]
    let review: PluginSchemaChangeReview
    // What the statements do that their text doesn't say. Review Changes and the gate's sheet both show it.
    var warning: String?
    // As the server had it when the statements were written. Nil where they touch none.
    var replicaIdentity: ReplicaIdentity?

    static func warning(for changes: [SchemaChange], databaseType: DatabaseType) -> String? {
        let changesIndex = changes.contains { if case .modifyIndex = $0 { true } else { false } }
        guard changesIndex else { return nil }
        let lost = String(localized: """
            Changing an index creates it again. A setting this tab doesn't show, such as its tablespace, filegroup or \
            compression, isn't kept.
            """)
        guard ReplicaIdentity.exists(on: databaseType) else { return lost }
        return lost + " " + String(localized: "Its comment isn't kept either.")
    }
}
