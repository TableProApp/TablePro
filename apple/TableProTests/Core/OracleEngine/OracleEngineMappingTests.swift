import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

struct OracleEngineMappingTests {
    // MARK: - Columns

    @Test("DATE keeps its name and is classified with its time of day")
    func dateHoldsATime() throws {
        let meta = try #require(OracleColumnClass.resultMeta(columns: ["ID", "MADE"], typeNames: ["NUMBER", "DATE"]))
        #expect(meta.map(\.dataType) == ["NUMBER", "DATE"])
        #expect(meta.map(\.classificationTypeName) == [nil, "TIMESTAMP(0)"])
        #expect(OracleColumnClass.resultMeta(columns: ["ID"], typeNames: ["NUMBER"]) == nil)
    }

    private func column(
        defaultValue: String? = nil,
        generatedSql: String? = nil,
        identity: EngineIdentity? = nil,
        onNull: EngineDefaultOnNull? = nil
    ) -> PluginColumnInfo {
        OracleEngineDriver.columnInfo(StructureColumn(
            name: "C", typeName: "NUMBER(10)", nullable: true, defaultValue: defaultValue,
            primaryKey: false, autoIncrement: identity != nil, generated: generatedSql != nil, comment: "note",
            identity: identity, generatedSql: generatedSql, defaultOnNull: onNull
        ))
    }

    @Test("A generated column shows what it is computed from, and no default")
    func generatedColumn() {
        let generated = column(defaultValue: "1", generatedSql: "A + B")
        #expect(generated.isGenerated)
        #expect(generated.generationKind == .virtual)
        #expect(generated.generationExpression == "A + B")
        #expect(generated.defaultValue == nil)
    }

    @Test("An identity column keeps its kind and shows no sequence as its default")
    func identityColumn() {
        #expect(column(defaultValue: "S.NEXTVAL", identity: .always).identityKind == .always)
        #expect(column(identity: .byDefault).identity?.kind == .byDefault)
        #expect(column(defaultValue: "S.NEXTVAL", identity: .always).defaultValue == nil)
        #expect(column(defaultValue: "1").identityKind == nil)
    }

    @Test("DEFAULT ON NULL goes to the host in front of the value and comes back from there", arguments: [
        (EngineDefaultOnNull?.none, "'x'"), (.insert, "ON NULL 'x'"),
        (.insertAndUpdate, "ON NULL FOR INSERT AND UPDATE 'x'"),
    ])
    func defaultOnNull(onNull: EngineDefaultOnNull?, text: String) {
        #expect(column(defaultValue: "'x'", onNull: onNull).defaultValue == text)
        let definition = PluginColumnDefinition(name: "C", dataType: "VARCHAR2(5)", defaultValue: text)
        let written = OracleEngineStructure.column(definition, supportsIdentity: true)
        #expect(written.defaultSql == "'x'")
        #expect(written.defaultOnNull == onNull)
    }

    @Test("A default a person typed is read whatever its case, and one that only begins alike is left alone")
    func typedDefault() {
        #expect(OracleColumnDefault(text: "on  null 0") == OracleColumnDefault(text: "ON NULL 0"))
        #expect(OracleColumnDefault(text: "ON NULLABLE").onNull == nil)
        #expect(OracleColumnDefault(text: "ON NULL").sql == "ON NULL")
    }

    @Test("Tables and views are listed by their kind, and nothing else")
    func objectKinds() {
        let kinds: [ObjectKindTag] = [.table, .materializedView, .partitionedTable, .view, .sequence, .procedure]
        #expect(kinds.map(OracleEngineDriver.tableType) == ["TABLE", "MATERIALIZED VIEW", "PARTITIONED TABLE", "VIEW", nil, nil])
    }

    @Test("An index keeps each key's direction, expressions and constraint, also for a column named like a direction")
    func indexes() {
        let read = EngineIndex(
            name: "UQ",
            keys: [
                .column(name: "PRICE DESC", descending: false), .column(name: "MADE", descending: true),
                .expression(sql: "LOWER(\"CODE\")", descending: true),
            ],
            unique: true, primary: false, isConstraint: true
        )
        let info = OracleEngineDriver.indexInfo(read)
        #expect(info.columns == ["PRICE DESC", "MADE", "LOWER(\"CODE\")"])
        #expect(info.descendingColumns == ["MADE", "LOWER(\"CODE\")"])
        #expect(info.isConstraint == true)

        let definition = EditableIndexDefinition.from(IndexInfo(info)).toPlugin()
        #expect(OracleEngineStructure.index(definition) == read)
    }

    @Test("A definition that would drop the view's triggers is refused with its text at hand")
    func watchedView() {
        func source(_ refusal: EditorRefusalTag?) -> ObjectSource {
            ObjectSource(sql: "CREATE OR REPLACE VIEW v", database: nil, opensInEditor: refusal == nil, refusal: refusal)
        }
        #expect((try? OracleEngineDriver.editorText(source(nil))) == "CREATE OR REPLACE VIEW v")
        let error = #expect(throws: PluginObjectSourceError.self) {
            try OracleEngineDriver.editorText(source(.losesTriggers))
        }
        guard case .notForEditor(let definition, let reason) = error else {
            Issue.record("The refusal should carry the text")
            return
        }
        #expect(definition == "CREATE OR REPLACE VIEW v")
        #expect(reason.contains("triggers"))
        #expect(error?.errorDescription == reason)
    }

    @Test("A key over two columns is one row for each")
    @Test("A disabled trigger goes to a file as its block, a slash and the statement that turns it off")
    func fileText() {
        let block = EngineScriptStatement(sql: "CREATE TRIGGER t BEGIN NULL; END;", isBlock: true)
        let disable = EngineScriptStatement(sql: "ALTER TRIGGER t DISABLE", isBlock: false)
        #expect(OracleEngineDriver.fileText([block]) == block.sql)
        #expect(OracleEngineDriver.fileText([block, disable]) == "\(block.sql)\n/\n\(disable.sql)")
    }

    func foreignKeys() {
        let keys = OracleEngineDriver.foreignKeyInfo(StructureForeignKey(
            name: "FK", columns: ["A", "B"], refSchema: "HR", refTable: "P", refColumns: ["X", "Y"],
            onDelete: "CASCADE", onUpdate: nil
        ))
        #expect(keys.map(\.column) == ["A", "B"])
        #expect(keys.map(\.referencedColumn) == ["X", "Y"])
        #expect(keys.map(\.onDelete) == ["CASCADE", "CASCADE"])
        #expect(keys.map(\.onUpdate) == ["NO ACTION", "NO ACTION"])
    }

    // MARK: - Values

    @Test("A parameter carries the type and kind the host knows")
    func parameters() {
        var context = PluginStatementContext()
        context.parameterTypeNames = ["VARCHAR2(10)", nil]
        let parameters = OracleEngineParameters.parameters([.text("00123"), .bytes(Data([1])), .null], context: context)

        #expect(parameters.map(\.typeName) == ["VARCHAR2(10)", nil, nil])
        #expect(parameters.map(\.value) == [.text(text: "00123"), .bytes(bytes: Data([1])), .null])
    }

    // MARK: - Releases

    @Test("A release says what its SQL can do", arguments: [
        ("11.2.0.4.0", false, false), ("12.1.0.2.0", true, false), ("19.22.0.0.0", true, false), ("23.26.0.0.0", true, true),
    ])
    func releases(version: String, hasIdentity: Bool, needsNoFrom: Bool) throws {
        let release = try #require(OracleServerRelease(version: version))
        #expect(release.hasIdentityColumns == hasIdentity)
        #expect(release.hasRowLimitingClause == hasIdentity)
        #expect(release.selectsWithoutFrom == needsNoFrom)
    }

    // MARK: - Row writes

    private func rows(key: [String] = ["ID"], types: [String: String] = [:]) -> OracleEngineRows {
        var context = PluginRowWriteContext()
        context.columnTypeNames = types
        return OracleEngineRows(columns: ["ID", "NOTE"], primaryKeyColumns: key, context: context)
    }

    @Test("Changes keep the host's order, and rows it dropped are left out")
    func changeOrder() {
        let changes = [
            PluginRowChange(rowIndex: 4, type: .delete, cellChanges: [], originalRow: [.text("4"), .null]),
            PluginRowChange(
                rowIndex: 1, type: .update,
                cellChanges: [(columnIndex: 1, columnName: "NOTE", oldValue: .null, newValue: .text("b"))],
                originalRow: [.text("1"), .null]
            ),
            PluginRowChange(rowIndex: 9, type: .insert, cellChanges: [], originalRow: nil),
            PluginRowChange(rowIndex: 7, type: .insert, cellChanges: [], originalRow: nil),
        ]

        let mapped = rows().changes(
            changes, insertedRowData: [7: [.text("7"), .null]], deletedRowIndices: [4], insertedRowIndices: [7]
        )

        #expect(mapped == [
            .delete(row: 4, original: [.text(text: "4"), .null]),
            .update(
                row: 1, cells: [EngineCellEdit(column: "NOTE", cell: .value(value: .text(text: "b")))],
                original: [.text(text: "1"), .null]
            ),
            .insert(row: 7, cells: [.value(value: .text(text: "7")), .value(value: .null)]),
        ])
    }

    @Test("An edited key finds its row by the value it had when no whole row came")
    func editedKey() {
        let change = PluginRowChange(
            rowIndex: 0, type: .update,
            cellChanges: [(columnIndex: 0, columnName: "ID", oldValue: .text("1"), newValue: .text("2"))],
            originalRow: nil
        )
        let mapped = rows().changes([change], insertedRowData: [:], deletedRowIndices: [], insertedRowIndices: [])
        #expect(mapped == [
            .update(
                row: 0, cells: [EngineCellEdit(column: "ID", cell: .value(value: .text(text: "2")))],
                original: [.text(text: "1"), .null]
            ),
        ])
    }

    @Test("A refusal names its row and what is in the way")
    func refusals() {
        let rows = rows(types: ["NOTE": "BFILE"])
        let unwritable = rows.refusal(.Unwritable(row: 3, column: "NOTE"))
        #expect(unwritable.rowIndex == 3)
        #expect(unwritable.reason.contains("BFILE"))
        #expect(rows.refusal(.NoIdentity(row: 5)).rowIndex == 5)
        #expect(rows.refusal(.ServerOwned(row: 1, column: "ID")).reason.contains("ID"))
    }

    // MARK: - Structure

    @Test("Auto-increment is refused on 11g, next to a default, and once a column exists")
    func identityRefusals() {
        let plain = PluginColumnDefinition(name: "ID", dataType: "NUMBER")
        let identity = PluginColumnDefinition(name: "ID", dataType: "NUMBER", autoIncrement: true)
        let both = PluginColumnDefinition(name: "ID", dataType: "NUMBER", defaultValue: "1", autoIncrement: true)
        let elevenG = OracleServerRelease(major: 11, update: 2)
        let current = OracleServerRelease(major: 19)

        #expect(OracleEngineStructure.addRefusal(identity, release: elevenG)?.contains("11g") == true)
        #expect(OracleEngineStructure.addRefusal(identity, release: current) == nil)
        #expect(OracleEngineStructure.addRefusal(both, release: current) != nil)
        #expect(OracleEngineStructure.addRefusal(plain, release: elevenG) == nil)
        #expect(OracleEngineStructure.modifyRefusal(oldColumn: plain, newColumn: identity) != nil)
        #expect(OracleEngineStructure.modifyRefusal(oldColumn: plain, newColumn: plain) == nil)
    }

    // MARK: - Filters

    @Test("A raw filter is passed on as SQL, a blank one is dropped, and an unknown operator writes no rule")
    func filters() {
        func rule(_ column: String, _ op: String, _ value: String) -> EngineFilterRule? {
            OracleEngineFilters.rule(for: PluginQueryFilter(column: column, op: op, value: value), kinds: ["N": .integer])
        }
        #expect(rule("__RAW__", "", "ID > 3") == .raw(sql: "ID > 3"))
        #expect(rule("__RAW__", "", "  ") == nil)
        #expect(rule("N", "SOUNDS LIKE", "3") == nil)
        guard case .column(let column, let kind, let op, let value, _, _) = rule("N", "=", "3") else {
            Issue.record("An operator Oracle has should make a rule")
            return
        }
        #expect(column == "N")
        #expect(kind == .number)
        #expect(op == .equal)
        #expect(value == "3")
    }

    @Test("BETWEEN splits the bounds the host joined, a comma in either of them included", arguments: [
        ("1,5", "5", "1", "5"), ("a,b,c,d", "c,d", "a,b", "c,d"), ("1,5", nil, "1", "5"), ("1", "5", "1", "5"),
    ])
    func betweenBounds(value: String, second: String?, lower: String, upper: String) {
        let filter = PluginQueryFilter(
            column: "N", op: "BETWEEN", value: value, isCaseSensitive: true, secondValue: second, elementScope: nil
        )
        guard case .column(_, _, .between, let from, let to, _) = OracleEngineFilters.rule(for: filter, kinds: [:]) else {
            Issue.record("BETWEEN should make a rule")
            return
        }
        #expect(from == lower)
        #expect(to == upper)
    }

    // MARK: - Principals

    @Test("Users read in one container are not changed in another")
    func containers() throws {
        func database(_ listed: String?, _ changed: String?) throws -> String? {
            try OracleEnginePrincipals.database(EnginePrincipalDatabase(listed: listed, changed: changed))
        }
        #expect(try database("SALES", "SALES") == "SALES")
        #expect(try database("SALES", nil) == "SALES")
        #expect(try database(nil, nil) == nil)
        let error = #expect(throws: OracleEngineError.self) { try database("SALES", "HR") }
        #expect(error?.failure == .containersDiffer(listed: "SALES", editor: "HR"))
    }

    @Test("A privilege a role can't have is named")
    func roleRefusals() {
        func sentence(_ code: String, _ subject: String?) -> String? {
            OracleEnginePrincipals.sentence(for: EnginePrincipalRefusal(code: code, subject: subject, column: nil))
        }
        #expect(sentence("principal.role_privilege", "REFERENCES")?.contains("REFERENCES") == true)
        #expect(sentence("principal.role_grant_option", "SELECT")?.contains("SELECT") == true)
        #expect(sentence("principal.rename", nil) == nil)
    }

    @Test("A schema stands where the host puts a database, and a grant on one is not written")
    func privilegeScopes() {
        let table = PluginPrivilegeScope.table(database: "HR", schema: nil, table: "EMP")
        #expect(OracleEnginePrincipals.scope(table) == .table(name: TableName(schema: "HR", name: "EMP")))
        #expect(OracleEnginePrincipals.scope(EnginePrivilegeScope.schema(name: "HR")) == .database("HR"))
        #expect(OracleEnginePrincipals.grants([
            PluginGrantInfo(privilege: "SELECT", scope: .database("HR"), isGrantable: false),
        ]) == nil)
        #expect(OracleEnginePrincipals.grants([
            PluginGrantInfo(privilege: "SELECT", scope: table, isGrantable: true),
        ])?.count == 1)
    }
}
