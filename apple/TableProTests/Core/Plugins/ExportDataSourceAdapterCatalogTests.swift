import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class CommentingStubDriver: PluginDriverStub, @unchecked Sendable {
    let commentableTypes: Set<String>
    private(set) var metadataReads: [String] = []
    private(set) var indexReads: [String] = []

    init(commentableTypes: Set<String>) {
        self.commentableTypes = commentableTypes
    }

    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        commentableTypes.contains(objectType) ? "COMMENT ON \(objectType) \(name)" : nil
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        metadataReads.append("\(schema ?? "").\(table)")
        return PluginTableMetadata(tableName: table, comment: table == "blank" ? "  " : "about \(table)")
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        indexReads.append("\(schema ?? "").\(table)")
        return [PluginIndexInfo(name: "\(table)_pkey", columns: ["id"], isPrimary: true)]
    }
}

private final class CatalogCommentStubDriver: PluginDriverStub, @unchecked Sendable {
    private(set) var metadataReads = 0

    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        "COMMENT ON \(objectType) \(name)"
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        metadataReads += 1
        return PluginTableMetadata(tableName: table, rowCount: 100_001, comment: "from metadata")
    }

    func fetchObjectComment(table: String, schema: String?) async throws -> String? {
        "from the catalog"
    }
}

private final class SchemaReadStubDriver: PluginDriverStub, @unchecked Sendable {
    private(set) var reads: [String] = []

    var exportBulkReads: PluginExportBulkReads { [.indexDDL, .dependentTypes] }

    func fetchAllIndexDDL(schema: String?) async throws -> [String: [String]] {
        reads.append("index \(schema ?? "")")
        return ["orders": ["CREATE INDEX orders_day ON sales.orders (day)"]]
    }

    func fetchAllCommentDDL(schema: String?) async throws -> [String: [String]] {
        reads.append("comments \(schema ?? "")")
        return ["orders": ["COMMENT ON TABLE sales.orders IS 'Orders'"]]
    }

    func fetchAllDependentSequences(schema: String?) async throws -> [String: [PluginSequenceInfo]] {
        reads.append("sequences \(schema ?? "")")
        return ["orders": [PluginSequenceInfo(name: "orders_id_seq", ddl: "CREATE SEQUENCE orders_id_seq;")]]
    }

    func fetchAllDependentTypes(schema: String?) async throws -> [String: [PluginEnumTypeInfo]] {
        reads.append("types \(schema ?? "")")
        return ["orders": [PluginEnumTypeInfo(name: "status", labels: ["new", "paid"])]]
    }
}

// The shared reads answer the sidebar and completion; the export's own reads throw where a String key would merge two
// names, so this stub tells the two apart by what each returns.
private final class ExportReadStubDriver: PluginDriverStub, @unchecked Sendable {
    private(set) var reads: [String] = []

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        reads.append("shared columns \(schema ?? "")")
        return [:]
    }

    func fetchAllColumnsForExport(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        reads.append("export columns \(schema ?? "")")
        return ["orders": [PluginColumnInfo(name: "id", dataType: "bigint")]]
    }

    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        reads.append("shared foreign keys \(schema ?? "")")
        return [:]
    }

    func fetchAllForeignKeysForExport(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        reads.append("export foreign keys \(schema ?? "")")
        return ["orders": [PluginForeignKeyInfo(name: "fk", column: "c", referencedTable: "c", referencedColumn: "id")]]
    }

    func fetchAllIndexes(schema: String?) async throws -> [String: [PluginIndexInfo]] {
        reads.append("shared indexes \(schema ?? "")")
        return [:]
    }

    func fetchAllIndexesForExport(schema: String?) async throws -> [String: [PluginIndexInfo]] {
        reads.append("export indexes \(schema ?? "")")
        return ["orders": [PluginIndexInfo(name: "orders_pkey", columns: ["id"], isPrimary: true)]]
    }
}

private final class GrantingStubDriver: PluginDriverStub, PluginPrincipalManagement, @unchecked Sendable {
    func fetchPrincipals() async throws -> [PluginPrincipalInfo] { [] }
    func fetchPrivilegeCatalog() async throws -> PluginPrivilegeCatalog { PluginPrivilegeCatalog() }
    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] { [] }

    func fetchGrantStatementsForExport(for principal: PluginPrincipalRef) async throws -> [String] {
        ["GRANT R TO \(principal.name) WITH ADMIN OPTION"]
    }

    func generateCreatePrincipalSQL(definition: PluginPrincipalDefinition) -> [String]? { nil }
    func generateAlterPrincipalSQL(old: PluginPrincipalDefinition, new: PluginPrincipalDefinition) -> [String]? { nil }
    func generateSetPasswordSQL(principal: PluginPrincipalRef, password: String) -> [String]? { nil }
    func generateDropPrincipalSQL(principal: PluginPrincipalRef, options: PluginPrincipalDropOptions) -> [String]? { nil }
    func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]? { nil }
    func generateRevokeSQL(changeSet: PluginPrincipalChangeSet) -> [String]? { nil }
}

// The plain reads serve Compare and Object Copy, whose text names no schema.
private final class ExportDefinitionStubDriver: PluginDriverStub, @unchecked Sendable {
    func fetchDependentSequencesForExport(table: String, schema: String?) async throws -> [PluginSequenceInfo] {
        [PluginSequenceInfo(name: "counter", ddl: "CREATE SEQUENCE sales.counter;", schema: schema)]
    }

    func fetchDependentTypesForExport(table: String, schema: String?) async throws -> [PluginEnumTypeInfo] {
        [PluginEnumTypeInfo(name: "status", labels: ["new"], schema: schema)]
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String { "bare \(view)" }

    func fetchViewDefinitionForExport(view: String, schema: String?) async throws -> String {
        "\(schema ?? "").\(view)"
    }

    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] {
        [PluginTriggerInfo(
            name: "audit", table: "orders", schema: schema, timing: "AFTER", event: "INSERT", statement: "",
            definition: "bare audit"
        )]
    }

    func fetchTriggerDDLForExport(_ trigger: PluginTriggerInfo) async throws -> String {
        "\(trigger.schema ?? "").\(trigger.name)"
    }
}

private final class PlainDependentsStubDriver: PluginDriverStub, @unchecked Sendable {
    func fetchDependentSequences(table: String, schema: String?) async throws -> [(name: String, ddl: String)] {
        [(name: "counter", ddl: "CREATE SEQUENCE counter;")]
    }

    func fetchDependentTypes(table: String, schema: String?) async throws -> [(name: String, labels: [String])] {
        [(name: "status", labels: ["new"])]
    }
}

// Every listing holds each name in both Unicode forms, composed first, as a server that keeps them apart answers.
private final class TwinNamesStubDriver: PluginDriverStub, @unchecked Sendable {
    static let composed = "caf\u{E9}"
    static let decomposed = "cafe\u{301}"
    private static let names = [composed, decomposed]

    func fetchSequences(schema: String?) async throws -> [PluginSequenceInfo] {
        Self.names.map { PluginSequenceInfo(name: $0, ddl: "\(schema ?? "").\($0)", schema: schema) }
    }

    func fetchUserDefinedTypes(schema: String?) async throws -> [PluginUserDefinedTypeInfo] {
        Self.names.map { PluginUserDefinedTypeInfo(name: $0, kind: .enumeration, schema: schema, definition: "\(schema ?? "").\($0)") }
    }

    func fetchUserDefinedType(_ type: PluginUserDefinedTypeInfo) async throws -> PluginUserDefinedTypeInfo { type }

    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo] {
        Self.names.map { PluginRoutineInfo(name: $0, kind: .function, schema: schema) }
    }

    func fetchRoutineDDLForExport(_ routine: PluginRoutineInfo) async throws -> String {
        "\(routine.schema ?? "").\(routine.name)"
    }

    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] {
        Self.names.map {
            PluginTriggerInfo(name: "audit", table: $0, schema: schema, timing: "AFTER", event: "INSERT", statement: "")
        }
    }

    func fetchTriggerDDLForExport(_ trigger: PluginTriggerInfo) async throws -> String {
        "\(trigger.schema ?? "").\(trigger.table ?? "")"
    }
}

struct ExportDataSourceAdapterCatalogTests {
    private func adapter(_ stub: CommentingStubDriver) -> ExportDataSourceAdapter {
        let driver = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .postgresql), pluginDriver: stub)
        return ExportDataSourceAdapter(driver: driver, databaseType: .postgresql)
    }

    private func object(_ name: String, kind: PluginExportObjectKind) -> PluginExportTable {
        PluginExportTable(name: name, databaseName: "sales", tableType: kind.rawValue, schema: "sales", kind: kind)
    }

    @Test("A dump has every grant the driver writes, though the editor lists none")
    func grantsTheEditorDoesNotList() async throws {
        let driver = PluginDriverAdapter(
            connection: TestFixtures.makeConnection(type: .oracle), pluginDriver: GrantingStubDriver()
        )
        let source = ExportDataSourceAdapter(driver: driver, databaseType: .oracle)
        #expect(try await source.fetchGrantStatements(principal: "U", host: nil) == ["GRANT R TO U WITH ADMIN OPTION"])
    }

    @Test("A comment is read for the kinds the engine can comment on, in the object's own schema")
    func commentIsReadWhereTheEngineStoresOne() async throws {
        let stub = CommentingStubDriver(commentableTypes: ["TABLE"])
        let source = adapter(stub)

        #expect(try await source.fetchObjectComment(object("orders", kind: .table)) == "about orders")
        #expect(try await source.fetchObjectComment(object("recent", kind: .view)) == nil)
        #expect(try await source.fetchObjectComment(object("blank", kind: .table)) == nil)
        #expect(stub.metadataReads == ["sales.orders", "sales.blank"])
    }

    @Test("An engine that stores no comments is never asked for table metadata, which may count rows")
    func noCommentsMeansNoMetadataRead() async throws {
        let stub = CommentingStubDriver(commentableTypes: [])
        let source = adapter(stub)

        #expect(try await source.fetchObjectComment(object("orders", kind: .table)) == nil)
        #expect(stub.metadataReads.isEmpty)
    }

    @Test("A driver that reads its comment from the catalog is never asked for table metadata")
    func catalogCommentSkipsTheMetadataRead() async throws {
        let stub = CatalogCommentStubDriver()
        let driver = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .duckdb), pluginDriver: stub)
        let source = ExportDataSourceAdapter(driver: driver, databaseType: .duckdb)

        #expect(try await source.fetchObjectComment(object("orders", kind: .table)) == "from the catalog")
        #expect(try await driver.fetchObjectComment(tableName: "orders", schema: nil) == "from the catalog")
        #expect(stub.metadataReads == 0)
    }

    @Test("Indexes are read from the driver in the container the export named")
    func indexesComeFromTheNamedContainer() async throws {
        let stub = CommentingStubDriver(commentableTypes: [])
        let indexes = try await adapter(stub).fetchIndexes(table: "orders", databaseName: "sales")

        #expect(indexes.map { $0.name } == ["orders_pkey"])
        #expect(stub.indexReads == ["sales.orders"])
    }

    @Test("Schema-wide export reads come from the driver in the container the export named, under the driver's gate")
    func schemaReadsComeFromTheNamedContainer() async throws {
        let stub = SchemaReadStubDriver()
        let driver = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .postgresql), pluginDriver: stub)
        let source = ExportDataSourceAdapter(driver: driver, databaseType: .postgresql)

        let indexDDL = try await source.fetchAllIndexDDL(databaseName: "sales")
        let commentDDL = try await source.fetchAllCommentDDL(databaseName: "sales")
        let sequences = try await source.fetchAllDependentSequences(databaseName: "sales")
        let types = try await source.fetchAllDependentTypes(databaseName: "sales")

        #expect(source.bulkReads == [.indexDDL, .dependentTypes])
        #expect(indexDDL == ["orders": ["CREATE INDEX orders_day ON sales.orders (day)"]])
        #expect(commentDDL == ["orders": ["COMMENT ON TABLE sales.orders IS 'Orders'"]])
        #expect(sequences["orders"]?.map { $0.ddl } == ["CREATE SEQUENCE orders_id_seq;"])
        #expect(types["orders"]?.map { $0.labels } == [["new", "paid"]])
        #expect(stub.reads == ["index sales", "comments sales", "sequences sales", "types sales"])
    }

    @Test("An export's column, key and index group reads come from the driver's export reads, not the shared ones")
    func groupReadsUseTheExportReads() async throws {
        let stub = ExportReadStubDriver()
        let driver = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .postgresql), pluginDriver: stub)
        let source = ExportDataSourceAdapter(driver: driver, databaseType: .postgresql)

        let columns = try await source.fetchAllColumns(databaseName: "sales")
        let foreignKeys = try await source.fetchAllForeignKeys(databaseName: "sales")
        let indexes = try await source.fetchAllIndexes(databaseName: "sales")

        #expect(columns["orders"]?.map { $0.name } == ["id"])
        #expect(foreignKeys["orders"]?.map { $0.name } == ["fk"])
        #expect(indexes["orders"]?.map { $0.name } == ["orders_pkey"])
        #expect(stub.reads == ["export columns sales", "export foreign keys sales", "export indexes sales"])
    }

    @Test("A dump takes the definitions that name their own schema, not the ones the sidebar and Compare read")
    func definitionsComeFromTheExportReads() async throws {
        let driver = PluginDriverAdapter(
            connection: TestFixtures.makeConnection(type: .postgresql), pluginDriver: ExportDefinitionStubDriver()
        )
        let source = ExportDataSourceAdapter(driver: driver, databaseType: .postgresql)
        let trigger = PluginExportTable(
            name: "audit", databaseName: "sales", tableType: "trigger", schema: "sales", kind: .trigger, parentTable: "orders"
        )

        #expect(try await source.fetchObjectDDL(object("recent", kind: .view)) == "sales.recent")
        #expect(try await source.fetchObjectDDL(object("totals", kind: .materializedView)) == "sales.totals")
        #expect(try await source.fetchObjectDDL(trigger) == "sales.audit")
        let sequences = try await source.fetchDependentSequences(table: "orders", databaseName: "sales")
        let types = try await source.fetchDependentTypes(table: "orders", databaseName: "sales")
        #expect(sequences.map { $0.schema } == ["sales"])
        #expect(sequences.map { $0.ddl } == ["CREATE SEQUENCE sales.counter;"])
        #expect(types.map { $0.schema } == ["sales"])
    }

    @Test("Two objects, and two schemas, whose names differ only in Unicode form each keep their own definition")
    func twinNamesAreMatchedByBytes() async throws {
        let driver = PluginDriverAdapter(
            connection: TestFixtures.makeConnection(type: .postgresql), pluginDriver: TwinNamesStubDriver()
        )
        let source = ExportDataSourceAdapter(driver: driver, databaseType: .postgresql)
        let names = [TwinNamesStubDriver.composed, TwinNamesStubDriver.decomposed]

        for schema in names {
            for name in names {
                for kind in [PluginExportObjectKind.sequence, .userType, .routine, .trigger] {
                    let object = PluginExportTable(
                        name: kind == .trigger ? "audit" : name, databaseName: schema,
                        tableType: kind == .routine ? "function" : kind.rawValue, schema: schema, kind: kind,
                        parentTable: kind == .trigger ? name : nil
                    )
                    let ddl = try await source.fetchObjectDDL(object)
                    #expect(ddl.utf8.elementsEqual("\(schema).\(name)".utf8), "\(kind.rawValue)")
                }
            }
        }
    }

    @Test("A driver with only the plain dependent reads still gives a dump its sequences and types, with no schema")
    func plainDependentReadsStillAnswer() async throws {
        let driver = PluginDriverAdapter(
            connection: TestFixtures.makeConnection(type: .postgresql), pluginDriver: PlainDependentsStubDriver()
        )
        let source = ExportDataSourceAdapter(driver: driver, databaseType: .postgresql)

        let sequences = try await source.fetchDependentSequences(table: "orders", databaseName: "sales")
        let types = try await source.fetchDependentTypes(table: "orders", databaseName: "sales")
        #expect(sequences.map { $0.ddl } == ["CREATE SEQUENCE counter;"])
        #expect(sequences.map { $0.schema } == [nil])
        #expect(types.map { $0.labels } == [["new"]])
        #expect(types.map { $0.schema } == [nil])
    }
}
