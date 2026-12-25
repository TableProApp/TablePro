import Foundation
import TableProPluginKit
import TableProTrinoCore

extension TrinoPluginDriver {
    func generateAddColumnSQL(table: String, schema: String?, column: PluginColumnDefinition) -> String? {
        TrinoDDLSQL.addColumn(qualifiedTable: qualifiedName(table: table, schema: schema), column: columnSpec(column))
    }

    func generateDropColumnSQL(table: String, schema: String?, columnName: String) -> String? {
        TrinoDDLSQL.dropColumn(qualifiedTable: qualifiedName(table: table, schema: schema), name: columnName)
    }

    func generateModifyColumnStatements(
        table: String,
        schema: String?,
        oldColumn: PluginColumnDefinition,
        newColumn: PluginColumnDefinition
    ) -> [String]? {
        TrinoDDLSQL.modifyColumn(
            qualifiedTable: qualifiedName(table: table, schema: schema),
            old: columnSpec(oldColumn),
            new: columnSpec(newColumn),
            flavor: flavor
        )
    }

    func generateCreateTableStatements(definition: PluginCreateTableDefinition, schema: String?) -> [String]? {
        TrinoDDLSQL.createTable(
            qualifiedTable: qualifiedName(table: definition.tableName, schema: schema),
            columns: definition.columns.map(columnSpec),
            tableComment: nil,
            ifNotExists: definition.ifNotExists
        ).map { [$0] }
    }

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        switch operation {
        case .addColumn(let added):
            return Self.unwritableTypeRefusal(for: added)
        case .modifyColumn(let old, let new):
            if TrinoDDLSQL.requiresUnsupportedNotNull(old: columnSpec(old), new: columnSpec(new), flavor: flavor) {
                return String(
                    format: String(localized: "Trino cannot make %@ refuse NULL once the column exists."),
                    old.name
                )
            }
            if TrinoDDLSQL.requiresUnsupportedComment(old: columnSpec(old), new: columnSpec(new), flavor: flavor) {
                return String(
                    format: String(localized: "Presto cannot change the comment of %@ once the column exists."),
                    old.name
                )
            }
            if old.defaultValue != new.defaultValue {
                return String(format: String(localized: "The default of %@ cannot be changed here."), old.name)
            }
            return old.dataType == new.dataType ? nil : Self.unwritableTypeRefusal(for: new)
        default:
            return nil
        }
    }

    private static func unwritableTypeRefusal(for column: PluginColumnDefinition) -> String? {
        guard !TrinoTypeMapper.isWritable(column.dataType) else { return nil }
        return unwritableTypeReason(column: column.name, type: column.dataType)
    }

    static func unwritableTypeReason(column: String, type: String) -> String {
        String(format: String(localized: "The type of column %@ does not read as one type: %@"), column, type)
    }

    // Presto has no COMMENT ON statement.
    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        guard flavor == .trino else { return nil }
        return TrinoDDLSQL.objectComment(
            qualifiedName: qualifiedName(table: name, schema: schema),
            objectType: objectType,
            comment: comment
        )
    }

    func createViewTemplate() -> String? {
        "CREATE OR REPLACE VIEW view_name AS\nSELECT column1, column2\nFROM table_name\nWHERE condition;"
    }

    private func columnSpec(_ column: PluginColumnDefinition) -> TrinoColumnSpec {
        TrinoColumnSpec(
            name: column.name,
            type: column.dataType,
            nullable: column.isNullable,
            comment: normalizedComment(column.comment)
        )
    }

    func normalizedComment(_ comment: String?) -> String? {
        guard let comment, !comment.isEmpty else { return nil }
        return comment
    }
}
