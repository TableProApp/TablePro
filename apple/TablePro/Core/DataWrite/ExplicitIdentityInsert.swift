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

    // The table a session last turned IDENTITY_INSERT on for, read from the texts sent through it. Neither engine says:
    // SQL Server has no view of it, and DM8 8.1's V$SESSIONS.CHK_IDENT stays N while a table holds it.
    enum Holder: Equatable, Sendable {
        case none
        // As the text named it, so an ON for it can be sent again.
        case table(String)
        // A text mentioned the setting in a way this reading cannot follow.
        case unknown
    }

    static func holder(after texts: [String], from start: Holder) -> Holder {
        texts.reduce(start) { holder, text in
            guard text.range(of: "IDENTITY_INSERT", options: .caseInsensitive) != nil else { return holder }
            let range = NSRange(text.startIndex..., in: text)
            let matches = switchPattern?.matches(in: text, range: range) ?? []
            guard !matches.isEmpty else { return .unknown }
            return matches.reduce(holder) { held, match in
                guard let nameRange = Range(match.range(at: 1), in: text),
                      let switchRange = Range(match.range(at: 2), in: text) else { return .unknown }
                let name = String(text[nameRange])
                guard text[switchRange].uppercased() == "OFF" else { return .table(name) }
                if case .table(let current) = held, sameTable(current, name) { return .none }
                return held
            }
        }
    }

    // A name is quoted or plain parts joined by dots, never a `;`, since a restore sends it again.
    private static let switchPattern: NSRegularExpression? = {
        let part = #"(?:\[[^\]\n;]*\]|"[^"\n;]*"|[\w$#@]+)"#
        return try? NSRegularExpression(
            pattern: #"\bSET\s+IDENTITY_INSERT\s+("# + part + #"(?:\s*\.\s*"# + part + #")*)\s+(ON|OFF)\b"#,
            options: .caseInsensitive
        )
    }()

    private static func sameTable(_ lhs: String, _ rhs: String) -> Bool {
        func bare(_ name: String) -> String {
            name.filter { !"[]\"".contains($0) && !$0.isWhitespace }.lowercased()
        }
        return bare(lhs) == bare(rhs)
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
