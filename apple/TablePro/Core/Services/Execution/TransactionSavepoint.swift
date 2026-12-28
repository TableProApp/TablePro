//
//  TransactionSavepoint.swift
//  TablePro
//

import Foundation

internal struct TransactionSavepoint: Equatable, Sendable {
    let open: String
    let release: String?
    let rollback: String

    // SQL Server and Oracle have no RELEASE; a savepoint lasts until the transaction ends.
    nonisolated static func of(_ family: TransactionEngineFamily, name: String) -> TransactionSavepoint? {
        switch family {
        case .postgres, .cockroach, .mysql, .sqlite:
            return TransactionSavepoint(
                open: "SAVEPOINT \(name)", release: "RELEASE SAVEPOINT \(name)", rollback: "ROLLBACK TO SAVEPOINT \(name)"
            )
        case .sqlServer:
            return TransactionSavepoint(
                open: "SAVE TRANSACTION \(name)", release: nil, rollback: "ROLLBACK TRANSACTION \(name)"
            )
        case .oracle:
            return TransactionSavepoint(
                open: "SAVEPOINT \(name)", release: nil, rollback: "ROLLBACK TO SAVEPOINT \(name)"
            )
        // Teradata has no savepoint.
        case .redshift, .duckdb, .redis, .teradata, .dameng, .other:
            return nil
        }
    }
}
