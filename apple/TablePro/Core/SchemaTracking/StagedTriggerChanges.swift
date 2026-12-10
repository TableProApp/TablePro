//
//  StagedTriggerChanges.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar

// A trigger created, edited or dropped on the Structure view, waiting for Save with the table's other changes.
struct StagedTriggerChange: Equatable, Identifiable, Sendable {
    enum Kind: Equatable, Sendable {
        case create
        // The definition read before the edit, so an engine that drops first can put the trigger back.
        case edit(originalName: String, originalDefinition: String)
        case drop
    }

    let id: UUID
    let name: String
    let kind: Kind
    // The text Save runs; for a drop the driver builds the statement.
    let sql: String

    init(id: UUID = UUID(), name: String, kind: Kind, sql: String) {
        self.id = id
        self.name = name
        self.kind = kind
        self.sql = sql
    }

    var isDrop: Bool { kind == .drop }

    var originalName: String? {
        switch kind {
        case .create: nil
        case .edit(let originalName, _): originalName
        case .drop: name
        }
    }
}

// The staging rules, kept pure so the list, the undo history and Save agree on what one gesture leaves staged.
enum StagedTriggerChanges {
    static func creating(_ sql: String, databaseType: DatabaseType, in staged: [StagedTriggerChange]) -> [StagedTriggerChange] {
        staged + [StagedTriggerChange(name: name(in: sql, databaseType: databaseType), kind: .create, sql: sql)]
    }

    // A staged create stays a create with the new text; an existing trigger keeps its first read definition.
    static func editing(
        _ entryID: UUID?,
        existing trigger: String?,
        originalDefinition: String,
        sql: String,
        databaseType: DatabaseType,
        in staged: [StagedTriggerChange]
    ) -> [StagedTriggerChange] {
        var result = staged
        let parsedName = name(in: sql, databaseType: databaseType)
        if let entryID, let index = result.firstIndex(where: { $0.id == entryID }) {
            let entry = result[index]
            switch entry.kind {
            case .create:
                result[index] = StagedTriggerChange(id: entry.id, name: parsedName, kind: .create, sql: sql)
            case .edit(let originalName, let definition):
                result[index] = StagedTriggerChange(
                    id: entry.id, name: parsedName, kind: .edit(originalName: originalName, originalDefinition: definition), sql: sql
                )
            case .drop:
                return staged
            }
            return result
        }
        guard let trigger else { return staged }
        return result + [StagedTriggerChange(
            name: parsedName,
            kind: .edit(originalName: trigger, originalDefinition: originalDefinition),
            sql: sql
        )]
    }

    // Dropping a staged create stages nothing; dropping an edited trigger replaces the edit.
    static func dropping(_ trigger: String, entryID: UUID?, in staged: [StagedTriggerChange]) -> [StagedTriggerChange] {
        if let entryID, let entry = staged.first(where: { $0.id == entryID }), entry.kind == .create {
            return staged.filter { $0.id != entryID }
        }
        let kept = staged.filter { $0.originalName != trigger }
        return kept + [StagedTriggerChange(name: trigger, kind: .drop, sql: "")]
    }

    static func unstaging(_ entryID: UUID, in staged: [StagedTriggerChange]) -> [StagedTriggerChange] {
        staged.filter { $0.id != entryID }
    }

    static func entry(forExisting trigger: String, in staged: [StagedTriggerChange]) -> StagedTriggerChange? {
        staged.first { $0.originalName == trigger }
    }

    private static let headerReach = 8

    // The name after CREATE [OR REPLACE] [CONSTRAINT] TRIGGER [IF NOT EXISTS], without a schema or quotes.
    static func name(in sql: String, databaseType: DatabaseType) -> String {
        let code = SQLCodeProjection.code(of: sql, grammar: databaseType.lexicalGrammar, revealingExecutableComments: true)
        let tokens = code.split { $0.isWhitespace || $0 == "(" || $0 == ";" }.map(String.init)
        let skipped: Set<String> = ["OR", "REPLACE", "ALTER", "CONSTRAINT", "TEMP", "TEMPORARY", "DEFINER", "IF", "NOT", "EXISTS"]
        for (index, token) in tokens.enumerated() where token.uppercased() == "CREATE" {
            let header = tokens[(index + 1)...].prefix(headerReach)
            guard let triggerIndex = header.firstIndex(where: { $0.uppercased() == "TRIGGER" }) else { continue }
            guard let raw = tokens[(triggerIndex + 1)...].first(where: { !skipped.contains($0.uppercased()) }) else { break }
            let last = raw.split(separator: ".").last.map(String.init) ?? raw
            let unquoted = last.trimmingCharacters(in: CharacterSet(charactersIn: "\"`[]"))
            if !unquoted.isEmpty { return unquoted }
        }
        return String(localized: "New Trigger")
    }
}
