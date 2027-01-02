//
//  SchemaOperationRefusal.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal struct SchemaOperationRefusedError: LocalizedError, Equatable {
    let reason: String

    var errorDescription: String? { reason }
}

internal enum SchemaOperationRefusal {
    static func reason(for change: SchemaChange, driver: any PluginDatabaseDriver) -> String? {
        switch change {
        case .addColumn(let column):
            return driver.schemaOperationRefusal(.addColumn(column.toPlugin()))
        case .addIndex(let index):
            return driver.schemaOperationRefusal(.addIndex(index.toPlugin()))
        case .modifyIndex(let old, let new):
            return driver.schemaOperationRefusal(.dropIndex(old.toPlugin(asRead: true)))
                ?? driver.schemaOperationRefusal(.modifyIndex(old: old.toPlugin(asRead: true), new: new.toPlugin()))
                ?? driver.schemaOperationRefusal(.addIndex(new.toPlugin()))
                ?? lostClauses(old: old, new: new)
        case .deleteIndex(let index):
            return driver.schemaOperationRefusal(.dropIndex(index.toPlugin(asRead: true)))
        case .modifyCheckConstraint(let old, let new):
            if let refusal = driver.checkConstraintRefusal { return refusal }
            guard old.expression == new.expression else { return old.isValidated ? nil : unenforcedCheck(old.name) }
            guard old.name != new.name else { return nil }
            return driver.schemaOperationRefusal(.renameCheckConstraint(from: old.name, to: new.name))
        case .addCheckConstraint, .deleteCheckConstraint:
            return driver.checkConstraintRefusal
        case .modifyColumn(let old, let new):
            return driver.schemaOperationRefusal(.modifyColumn(old: old.toPlugin(), new: new.toPlugin()))
        case .deleteColumn(let column):
            return driver.schemaOperationRefusal(.dropColumn(column.toPlugin()))
        case .addForeignKey(let key), .modifyForeignKey(_, let key):
            return driver.schemaOperationRefusal(.addForeignKey(key.toPlugin()))
        case .deleteForeignKey, .modifyPrimaryKey, .modifyTableComment, .modifyTableCharacterSet, .modifyAutoIncrement:
            return nil
        }
    }

    // An index deleted and another added under its name is a new index, with an identity of its own.
    private static func lostClauses(old: EditableIndexDefinition, new: EditableIndexDefinition) -> String? {
        guard old.id == new.id else { return nil }
        guard let clauses = old.clausesLost(by: new) else {
            return String(
                format: String(localized: "Index %@ may have options TablePro can't read. Changing it here could lose them, so change it in SQL instead."),
                old.name
            )
        }
        guard !clauses.isEmpty else { return nil }
        return String(
            format: String(localized: "Index %1$@ uses %2$@. Changing it here would lose that, so change it in SQL instead."),
            old.name, clauses.joined(separator: ", ")
        )
    }

    // A change that drops the constraint and adds it back: the one added checks every row and is enforced, so one the
    // server holds disabled or unvalidated would come back enforced, or be lost when a row fails the check.
    static func unenforcedCheck(_ name: String) -> String {
        String(
            format: String(localized: """
                Check constraint %@ is not enforced on existing rows. Changing it here would drop it and add it back \
                enforced, so change it in SQL instead.
                """),
            name
        )
    }

    // A check constraint is an operation only when it is renamed. Primary key, comment and table option changes have no
    // case at all, and a foreign key's is asked only by `reason(for:driver:)`.
    static func operations(for change: SchemaChange) -> [PluginSchemaOperation] {
        switch change {
        case .addColumn(let column):
            return [.addColumn(column.toPlugin())]
        case .modifyColumn(let old, let new):
            return [.modifyColumn(old: old.toPlugin(), new: new.toPlugin())]
        case .deleteColumn(let column):
            return [.dropColumn(column.toPlugin())]
        case .addIndex(let index):
            return [.addIndex(index.toPlugin())]
        case .modifyIndex(let old, let new):
            return [.modifyIndex(old: old.toPlugin(asRead: true), new: new.toPlugin())]
        case .deleteIndex(let index):
            return [.dropIndex(index.toPlugin(asRead: true))]
        case .modifyCheckConstraint(let old, let new):
            guard old.expression == new.expression, old.name != new.name else { return [] }
            return [.renameCheckConstraint(from: old.name, to: new.name)]
        case .addCheckConstraint, .deleteCheckConstraint, .addForeignKey, .modifyForeignKey, .deleteForeignKey,
             .modifyPrimaryKey, .modifyTableComment, .modifyTableCharacterSet, .modifyAutoIncrement:
            return []
        }
    }

    static func reason(for definition: PluginCreateTableDefinition, driver: any PluginDatabaseDriver) -> String? {
        let operations = definition.columns.map(PluginSchemaOperation.addColumn)
            + definition.indexes.map(PluginSchemaOperation.addIndex) + [.createTable(definition)]
        return operations.lazy.compactMap { driver.schemaOperationRefusal($0) }.first
    }
}
