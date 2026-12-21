//
//  ExplicitIdentityInsert.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// An engine not listed has no form for an explicit identity value, so a write that needs one is refused.
enum ExplicitIdentityInsert: Equatable {
    case overridingSystemValue
    // ON before the inserts and OFF after, on one session. One table per session holds it: SQL Server refuses a
    // second, DM8 silently moves it, so a caller closes each table before opening the next.
    case identityInsertSession

    struct SessionStatements: Equatable, Sendable {
        let open: String
        let close: String
    }

    static func style(for databaseType: DatabaseType) -> ExplicitIdentityInsert? {
        switch databaseType {
        case .postgresql, .pglite, .kingbasees:
            return .overridingSystemValue
        case .mssql, .dameng:
            return .identityInsertSession
        default:
            return nil
        }
    }

    static func sessionStatements(for qualifiedTable: String) -> SessionStatements {
        SessionStatements(
            open: "SET IDENTITY_INSERT \(qualifiedTable) ON",
            close: "SET IDENTITY_INSERT \(qualifiedTable) OFF"
        )
    }

    // Asked of the target alone: a MySQL AUTO_INCREMENT key can land in an IDENTITY column, and an identity source in a
    // plain one.
    static func alwaysGenerated(in columns: [PluginColumnInfo]) -> Set<String> {
        Set(columns.filter { $0.identityKind == .always }.map(\.name))
    }

    // For a table the app is about to create. The other drivers write an auto-increment column that takes a value.
    static func alwaysGenerated(
        creating columns: [EditableColumnDefinition],
        on databaseType: DatabaseType
    ) -> Set<String> {
        guard [.mssql, .dameng, .teradata].contains(databaseType) else { return [] }
        return Set(columns.filter(\.autoIncrement).map(\.name))
    }
}
