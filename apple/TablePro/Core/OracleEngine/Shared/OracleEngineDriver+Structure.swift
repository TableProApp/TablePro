import Foundation
import TableProFFI
import TableProPluginKit

nonisolated extension OracleEngineDriver {
    // MARK: - Plans

    private func plan(_ change: EngineTableChange, table: String, schema: String?) -> EnginePlan? {
        engine?.planTableChange(table: tableName(table, schema: schema), change: change)
    }

    private func statements(_ change: EngineTableChange, table: String, schema: String?) -> [String]? {
        Self.statements(plan(change, table: table, schema: schema))
    }

    private func statement(_ change: EngineTableChange, table: String, schema: String?) -> String? {
        statements(change, table: table, schema: schema)?.first
    }

    static func statements(_ plan: EnginePlan?) -> [String]? {
        guard let plan, plan.refusal == nil, !plan.statements.isEmpty else { return nil }
        return plan.statements
    }

    // MARK: - Create

    func generateCreateTableStatements(definition: PluginCreateTableDefinition, schema: String?) -> [String]? {
        guard !definition.columns.isEmpty else { return nil }
        let hasIdentity = supportsIdentityColumns
        return statements(
            .create(
                columns: definition.columns.map { OracleEngineStructure.column($0, supportsIdentity: hasIdentity) },
                key: definition.columns.filter(\.isPrimaryKey).map(\.name),
                indexes: definition.indexes.map(OracleEngineStructure.index),
                foreignKeys: definition.foreignKeys.map(OracleEngineStructure.foreignKey)
            ),
            table: definition.tableName,
            schema: schema
        )
    }

    // An unknown release writes the identity: `schemaOperationRefusal` stops auto-increment on a known 11g.
    var supportsIdentityColumns: Bool { serverRelease?.hasIdentityColumns ?? true }

    func generateColumnDefinitionSQL(column: PluginColumnDefinition) -> String? {
        Self.statements(engine?.columnDefinition(
            column: OracleEngineStructure.column(column, supportsIdentity: supportsIdentityColumns)
        ))?.first
    }

    func generateForeignKeyDefinitionSQL(fk: PluginForeignKeyDefinition) -> String? {
        Self.statements(engine?.foreignKeyDefinition(key: OracleEngineStructure.foreignKey(fk)))?.first
    }

    func generateIndexDefinitionSQL(index: PluginIndexDefinition, tableName: String?) -> String? {
        statement(.addIndex(index: OracleEngineStructure.index(index)), table: tableName ?? "table", schema: nil)
    }

    // MARK: - Change

    func generateAddColumnStatements(table: String, schema: String?, column: PluginColumnDefinition) -> [String]? {
        let column = OracleEngineStructure.column(column, supportsIdentity: supportsIdentityColumns)
        return statements(.addColumn(column: column), table: table, schema: schema)
    }

    func generateModifyColumnStatements(
        table: String,
        schema: String?,
        oldColumn: PluginColumnDefinition,
        newColumn: PluginColumnDefinition
    ) -> [String]? {
        statements(
            .changeColumn(
                from: OracleEngineStructure.column(oldColumn, supportsIdentity: true),
                to: OracleEngineStructure.column(newColumn, supportsIdentity: true)
            ),
            table: table,
            schema: schema
        )
    }

    func generateDropColumnSQL(table: String, schema: String?, columnName: String) -> String? {
        statement(.dropColumn(name: columnName), table: table, schema: schema)
    }

    func generateAddIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String? {
        statement(.addIndex(index: OracleEngineStructure.index(index)), table: table, schema: schema)
    }

    func generateDropIndexSQL(table: String, schema: String?, indexName: String) -> String? {
        statement(.dropIndex(name: indexName), table: table, schema: schema)
    }

    func generateAddForeignKeySQL(table: String, schema: String?, fk: PluginForeignKeyDefinition) -> String? {
        statement(.addForeignKey(key: OracleEngineStructure.foreignKey(fk)), table: table, schema: schema)
    }

    func generateDropForeignKeySQL(table: String, schema: String?, constraintName: String) -> String? {
        statement(.dropForeignKey(name: constraintName), table: table, schema: schema)
    }

    // Unqualified in the current schema, so a dump restores into a schema of another name.
    func generateDropRelationSQL(name: String, kind: PluginExportObjectKind, schema: String?) -> String? {
        let owner = schema?.trimmingCharacters(in: .whitespacesAndNewlines)
        let isLocal = owner?.isEmpty != false || owner == currentSchema
        let target = TableName(schema: isLocal ? nil : owner, name: name)
        let plan: EnginePlan?
        switch kind {
        case .table: plan = engine?.planTableChange(table: target, change: .drop(cascade: false))
        case .view: plan = engine?.planObjectDrop(object: .view, name: target)
        case .materializedView: plan = engine?.planObjectDrop(object: .materializedView, name: target)
        default: plan = nil
        }
        return Self.statements(plan)?.first
    }

    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws {
        guard objectType != "VIEW" else { return try await renameView(name: name, schema: schema, to: newName) }
        guard let plan = plan(.rename(name: newName), table: name, schema: schema) else {
            throw OracleEngineError(.notConnected)
        }
        if let refusal = plan.refusal {
            throw OracleEngineError(.queryFailed(OracleEngineStructure.sentence(for: refusal, column: name)))
        }
        for statement in plan.statements {
            _ = try await follow(statement)
        }
    }

    // MARK: - Refusals

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        switch operation {
        case .reorderColumns:
            return columnReorderRefusal
        case .modifyColumn(let old, let new):
            return OracleEngineStructure.modifyRefusal(oldColumn: old, newColumn: new) ?? planRefusal(
                .changeColumn(
                    from: OracleEngineStructure.column(old, supportsIdentity: true),
                    to: OracleEngineStructure.column(new, supportsIdentity: true)
                ),
                column: old.name
            )
        case .addColumn(let column):
            return OracleEngineStructure.addRefusal(column, release: serverRelease) ?? planRefusal(
                .addColumn(column: OracleEngineStructure.column(column, supportsIdentity: supportsIdentityColumns)),
                column: column.name
            )
        case .addIndex, .renameCheckConstraint, .modifyIndex, .dropIndex, .dropColumn:
            return nil
        @unknown default:
            return nil
        }
    }

    // The table's name plays no part in what is refused.
    private func planRefusal(_ change: EngineTableChange, column: String) -> String? {
        plan(change, table: "T", schema: nil)?.refusal.map { OracleEngineStructure.sentence(for: $0, column: column) }
    }
}

nonisolated enum OracleEngineStructure {
    static func column(_ column: PluginColumnDefinition, supportsIdentity: Bool) -> EngineColumnDefinition {
        let isIdentity = column.autoIncrement && supportsIdentity
        return EngineColumnDefinition(
            name: column.name,
            typeName: column.ddlSpelling ?? column.dataType,
            nullable: column.isNullable,
            identity: isIdentity ? (column.identity?.kind == .always ? .always : .byDefault) : nil,
            defaultSql: isIdentity ? nil : column.defaultValue,
            generatedSql: column.ddlGenerationExpression ?? column.generationExpression,
            comment: column.comment
        )
    }

    static func index(_ index: PluginIndexDefinition) -> IndexInput {
        IndexInput(
            name: index.name,
            keys: index.columns.map { .column(name: $0, descending: false) },
            unique: index.isUnique,
            primary: false,
            predicate: nil
        )
    }

    static func foreignKey(_ key: PluginForeignKeyDefinition) -> ForeignKeyInput {
        ForeignKeyInput(
            name: key.name,
            columns: key.columns,
            refSchema: key.referencedSchema?.isEmpty == false ? key.referencedSchema : nil,
            refTable: key.referencedTable,
            refColumns: key.referencedColumns,
            onDelete: action(key.onDelete),
            onUpdate: nil
        )
    }

    static func action(_ rule: String) -> ReferentialActionTag? {
        switch rule.uppercased() {
        case "CASCADE": .cascade
        case "SET NULL": .setNull
        case "SET DEFAULT": .setDefault
        case "RESTRICT": .restrict
        default: nil
        }
    }

    static func addRefusal(_ column: PluginColumnDefinition, release: OracleServerRelease?) -> String? {
        guard column.autoIncrement else { return nil }
        if release?.hasIdentityColumns == false {
            return String(localized: "Oracle 11g has no identity columns, so a column cannot be auto-increment.")
        }
        guard column.defaultValue?.allSatisfy(\.isWhitespace) == false else { return nil }
        return String(localized: "An auto-increment column takes its values from a sequence, so it cannot also have a default.")
    }

    // A side whose catalog names no identity kind says nothing against the other's.
    static func modifyRefusal(oldColumn: PluginColumnDefinition, newColumn: PluginColumnDefinition) -> String? {
        let changesKind = oldColumn.identity?.kind.flatMap { old in newColumn.identity?.kind.map { $0 != old } } ?? false
        if oldColumn.autoIncrement != newColumn.autoIncrement || changesKind {
            return autoIncrementRefusal(oldColumn.name)
        }
        if oldColumn.generationExpression != newColumn.generationExpression
            || oldColumn.generationKind != newColumn.generationKind {
            return generationRefusal(oldColumn.name)
        }
        return nil
    }

    static func sentence(for refusal: SaveBlockerTag, column: String) -> String {
        switch refusal {
        case .unparsedDefault(let column), .unwritableDefault(let column):
            return String(format: String(localized: "The default of column %@ cannot be written as SQL."), column)
        case .invalidType(let column, _), .missingCatalogDeclaration(let column):
            return String(format: String(localized: "The type of column %@ cannot be written as SQL."), column)
        case .refused(let column, _, .identityColumn), .refused(let column, _, .alwaysNumbered):
            return autoIncrementRefusal(column)
        case .refused(let column, _, .generatedColumn):
            return generationRefusal(column)
        case .draft, .invalidNextAutoIncrement, .unsupported, .refused, .invalidIndexExpression,
             .unsupportedReferentialAction, .noTableSource, .unreplayableDependent:
            return String(format: String(localized: "Oracle cannot make this change to %@."), column)
        }
    }

    private static func autoIncrementRefusal(_ column: String) -> String {
        String(
            format: String(localized: "Auto Increment on %@ cannot be changed, because the column already exists."), column
        )
    }

    private static func generationRefusal(_ column: String) -> String {
        String(
            format: String(localized: "How %@ is calculated cannot be changed, because the column already exists."), column
        )
    }
}
