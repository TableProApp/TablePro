//
//  OraclePluginDriver+Rename.swift
//  OracleDriverPlugin
//

import Foundation
import TableProOracleCore
import TableProPluginKit

nonisolated extension OraclePluginDriver {
    // A qualified new name raises ORA-14047: Oracle renames in place and cannot move an object between schemas.
    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws {
        let quotedNewName = OracleObjectQueries.quoteIdentifier(newName)
        switch objectType {
        case "VIEW":
            try await renameView(name: name, owner: effectiveSchema(schema), to: quotedNewName)
        default:
            let quoted = OracleObjectQueries.quoteIdentifier(name)
            let target = schema.map { "\(OracleObjectQueries.quoteIdentifier($0)).\(quoted)" } ?? quoted
            _ = try await execute(query: "ALTER \(objectType) \(target) RENAME TO \(quotedNewName)")
        }
    }

    // `ALTER VIEW` has no RENAME (ORA-00922). `RENAME` takes no schema and works only in the login user's own, which the
    // rename's scope makes current; anywhere else it answers ORA-03001, which gives no reason. It renames a table or a
    // sequence of that name as readily, so the object has to still be the view the list showed.
    private func renameView(name: String, owner: String, to quotedNewName: String) async throws {
        let row = try await rawQuery(Self.viewCheckQuery(name)).rows.first
        guard row?.first?.stringValue == owner else {
            let format = String(localized: "Oracle renames a view only in the schema of the user signed in, so this view in %@ cannot be renamed.")
            throw OracleStatementError(message: String(format: format, owner))
        }
        guard row?.dropFirst().first?.stringValue == "Y" else {
            let format = String(localized: "%@ is no longer a view, so it was not renamed.")
            throw OracleStatementError(message: String(format: format, name))
        }
        _ = try await execute(query: "RENAME \(OracleObjectQueries.quoteIdentifier(name)) TO \(quotedNewName)")
    }

    private static func viewCheckQuery(_ name: String) -> String {
        let view = "SELECT 1 FROM \(OracleDictionary.view("USER_VIEWS")) WHERE VIEW_NAME = '\(OracleObjectQueries.escapeLiteral(name))'"
        let isView = "CASE WHEN EXISTS (\(view)) THEN 'Y' ELSE 'N' END"
        return "SELECT SYS_CONTEXT('USERENV', 'SESSION_USER'), \(isView) FROM \(OracleDictionary.dual)"
    }
}
