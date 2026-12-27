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
        return statements(creation(definition), table: definition.tableName, schema: schema)
    }

    private func creation(_ definition: PluginCreateTableDefinition) -> EngineTableChange {
        let hasIdentity = supportsIdentityColumns
        return .create(
            columns: definition.columns.map { OracleEngineStructure.column($0, supportsIdentity: hasIdentity) },
            key: definition.columns.filter(\.isPrimaryKey).map(\.name),
            indexes: definition.indexes.map(OracleEngineStructure.index),
            foreignKeys: definition.foreignKeys.map(OracleEngineStructure.foreignKey)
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

    func addIndexStatement(_ index: EngineIndex, table: String, schema: String?) -> String? {
        statement(.addIndex(index: index), table: table, schema: schema)
    }

    func generateDropIndexSQL(table: String, schema: String?, indexName: String) -> String? {
        statement(.dropIndex(name: indexName, schema: nil, isConstraint: false), table: table, schema: schema)
    }

    func generateDropIndexSQL(table: String, schema: String?, index: PluginIndexDefinition) -> String? {
        statement(
            .dropIndex(name: index.name, schema: index.schema, isConstraint: index.isConstraint),
            table: table,
            schema: schema
        )
    }

    func generateAddForeignKeySQL(table: String, schema: String?, fk: PluginForeignKeyDefinition) -> String? {
        statement(.addForeignKey(key: OracleEngineStructure.foreignKey(fk)), table: table, schema: schema)
    }

    func generateDropForeignKeySQL(table: String, schema: String?, constraintName: String) -> String? {
        statement(.dropForeignKey(name: constraintName), table: table, schema: schema)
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
                subject: old.name
            )
        case .addColumn(let column):
            return OracleEngineStructure.addRefusal(column, release: serverRelease) ?? planRefusal(
                .addColumn(column: OracleEngineStructure.column(column, supportsIdentity: supportsIdentityColumns)),
                subject: column.name
            )
        case .modifyIndex(let old, _):
            return OracleEngineStructure.unvalidatedRefusal(old)
        case .addIndex(let index):
            return planRefusal(.addIndex(index: OracleEngineStructure.index(index)), subject: index.name)
        case .addForeignKey(let key):
            return planRefusal(.addForeignKey(key: OracleEngineStructure.foreignKey(key)), subject: key.name)
        case .createTable(let definition):
            guard !definition.columns.isEmpty else { return nil }
            return planRefusal(creation(definition), table: definition.tableName, subject: definition.tableName)
        case .renameCheckConstraint, .dropIndex, .dropColumn:
            return nil
        @unknown default:
            return nil
        }
    }

    // The table's name plays a part only when the change makes the table.
    private func planRefusal(_ change: EngineTableChange, table: String = "T", subject: String) -> String? {
        plan(change, table: table, schema: nil)?.refusal.map { OracleEngineStructure.sentence(for: $0, column: subject) }
    }
}

nonisolated extension IndexKeyInput {
    var text: String {
        switch self {
        case .column(let name, _): name
        case .expression(let sql, _): sql
        }
    }

    var isDescending: Bool {
        switch self {
        case .column(_, let descending), .expression(_, let descending): descending
        }
    }

    var isExpression: Bool {
        switch self {
        case .column: false
        case .expression: true
        }
    }
}

nonisolated enum OracleEngineStructure {
    static func column(_ column: PluginColumnDefinition, supportsIdentity: Bool) -> EngineColumnDefinition {
        let isIdentity = column.autoIncrement && supportsIdentity
        let columnDefault = isIdentity ? nil : column.defaultValue.map(OracleColumnDefault.init(text:))
        return EngineColumnDefinition(
            name: column.name,
            typeName: column.ddlSpelling ?? column.dataType,
            nullable: column.isNullable,
            identity: isIdentity ? (column.identity?.kind == .always ? .always : .byDefault) : nil,
            defaultSql: columnDefault?.sql,
            defaultOnNull: columnDefault?.onNull,
            generatedSql: column.ddlGenerationExpression ?? column.generationExpression,
            comment: column.comment
        )
    }

    static func index(_ index: PluginIndexDefinition) -> EngineIndex {
        EngineIndex(
            name: index.name,
            schema: index.schema,
            keys: index.columns.map { key in
                let isDescending = index.descendingColumns?.contains(key) ?? false
                return index.expressions?.contains(key) == true
                    ? .expression(sql: key, descending: isDescending)
                    : .column(name: key, descending: isDescending)
            },
            unique: index.isUnique,
            primary: false,
            isConstraint: index.isConstraint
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

    // By the type `fetchTables` lists it under.
    static func relationKind(_ objectType: String) -> EngineRelationKind? {
        switch objectType.uppercased() {
        case "TABLE", "PARTITIONED TABLE": .table
        case "VIEW": .view
        case "MATERIALIZED VIEW": .materializedView
        default: nil
        }
    }

    // Oracle commits each statement, so a plan that fails halfway is put right with `undo`. Nil where nothing moves.
    static func reorderPlan(_ reorder: EngineColumnReorder, table: String) throws -> PluginColumnReorderPlan? {
        if let refusal = reorder.plan.refusal {
            throw OracleEngineError(.queryFailed(sentence(for: refusal, column: table)))
        }
        guard !reorder.plan.statements.isEmpty else { return nil }
        return PluginColumnReorderPlan(
            statements: reorder.plan.statements, compensation: reorder.undo, cost: .metadataOnly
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

    // Oracle keeps rows that break it. A new one would refuse them, once the old one is already dropped.
    static func unvalidatedRefusal(_ index: PluginIndexDefinition) -> String? {
        guard index.isConstraint, !index.isUnique else { return nil }
        return String(
            format: String(localized: """
                Constraint %@ is not enforced on existing rows. Changing it here would drop it and add it back \
                enforced, so change it in SQL instead.
                """),
            index.name
        )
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
        case .refused(let column, "generated_column", .unreadableDefinition):
            return String(format: String(localized: "How column %@ is calculated cannot be written as SQL."), column)
        case .refused(let column, "column_default", .unreadableDefinition):
            return String(format: String(localized: "The default of column %@ cannot be written as SQL."), column)
        case .draft("draft.name_too_long", let name?, _):
            return String(format: String(localized: "The name %@ is longer than this server allows."), name)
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
