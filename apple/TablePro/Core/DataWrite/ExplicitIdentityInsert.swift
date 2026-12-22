//
//  ExplicitIdentityInsert.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLQuoting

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

    static func mentions(_ text: String) -> Bool {
        text.range(of: "IDENTITY_INSERT", options: .caseInsensitive) != nil
    }

    // Only a text that is one switch counts. Anywhere else, in a branch, a string, a comment or beside other
    // statements, it may or may not have run, so the setting is then unknown.
    // `bareNamesIn`: where a bare name resolves when a schema switch moves it, so a restore names that schema.
    static func holder(
        after texts: [String],
        from start: Holder,
        bareNamesMove: Bool = false,
        bareNamesIn schema: String? = nil
    ) -> Holder {
        texts.reduce(start) { holder, text in
            guard mentions(text) else { return holder }
            let range = NSRange(location: 0, length: (text as NSString).length)
            guard let match = switchStatement?.firstMatch(in: text, range: range),
                  let nameRange = Range(match.range(at: 1), in: text),
                  let switchRange = Range(match.range(at: 2), in: text) else { return .unknown }
            var name = String(text[nameRange])
            if bareNamesMove, nameParts(name).count < 2 {
                guard let schema else { return .unknown }
                name = SQLQuoting.identifier(schema) + "." + name
            }
            guard text[switchRange].uppercased() == "OFF" else { return .table(name) }
            guard case .table(let current) = holder else { return holder }
            let (held, named) = (nameParts(current), nameParts(name))
            if held == named { return .none }
            // Another spelling of what may be the same table: this reading cannot tell.
            return held.last?.lowercased() == named.last?.lowercased() ? .unknown : holder
        }
    }

    // A name is quoted or plain parts joined by dots, never a `;`, since a restore sends it again.
    private static let switchStatement: NSRegularExpression? = {
        let part = #"(?:\[(?:[^\]\n;]|\]\])*\]|"(?:[^"\n;]|"")*"|[\w$#@]+)"#
        return try? NSRegularExpression(
            pattern: #"\A\s*SET\s+IDENTITY_INSERT\s+("# + part + #"(?:\s*\.\s*"# + part + #")*)\s+(ON|OFF)\s*;?\s*\z"#,
            options: .caseInsensitive
        )
    }()

    // Quoted parts exactly as written, plain parts folded, as both engines fold or ignore their case.
    private static func nameParts(_ name: String) -> [String] {
        var parts: [String] = []
        var current = String.UnicodeScalarView()
        var closing: Unicode.Scalar?
        var characters = Array(name.unicodeScalars)[...]
        while let character = characters.popFirst() {
            if let quote = closing {
                if character != quote {
                    current.append(character)
                } else if characters.first == quote {
                    current.append(characters.removeFirst())
                } else {
                    closing = nil
                }
                continue
            }
            switch character {
            case "[": closing = "]"
            case "\"": closing = "\""
            case ".": parts.append(String(current)); current = String.UnicodeScalarView()
            case _ where character.properties.isWhitespace: continue
            default: current.append(contentsOf: String(character).uppercased().unicodeScalars)
            }
        }
        parts.append(String(current))
        return parts
    }

    // For a table the app is about to create. PostgreSQL writes an ALWAYS identity as read and a serial otherwise, and
    // a serial before PostgreSQL 10, which refuses OVERRIDING; the other drivers write an auto-increment column that
    // takes a value. `serverVersion` is the driver's, "9.6.24" or "18.7".
    static func alwaysGenerated(
        creating columns: [EditableColumnDefinition],
        on databaseType: DatabaseType,
        serverVersion: String? = nil
    ) -> Set<String> {
        if style(for: databaseType) == .overridingSystemValue {
            let major = serverVersion.flatMap { Int($0.prefix { $0.isNumber }) }
            if let major, major < 10 { return [] }
            return Set(columns.filter { $0.identity?.kind == .always }.map(\.name))
        }
        guard [.mssql, .dameng, .teradata].contains(databaseType) else { return [] }
        return Set(columns.filter(\.autoIncrement).map(\.name))
    }
}
