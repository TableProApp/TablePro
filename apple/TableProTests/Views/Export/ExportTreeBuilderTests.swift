//
//  ExportTreeBuilderTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

/// The export tree's rules used to live inside `ExportDialog`, where the only way to reach them was
/// to open a real connection and click Export. These pin the ones that shipped as bugs: a schema
/// section that stayed shut over a correctly ticked row, a container listed with no objects in it,
/// and a row losing its checkboxes across the reload a format change causes.
@MainActor
struct ExportTreeBuilderTests {
    private final class FakeReader: ExportMetadataReading {
        var schemas: [String] = []
        var databases: [String] = []
        var tablesBySchema: [String: [TableInfo]] = [:]
        var flatTables: [TableInfo] = []
        var groupedTables: [CatalogName: [TableInfo]] = [:]
        var databasesFailing: Set<String> = []
        var failsDatabaseList = false
        var listsSchemaSets = true
        var extraListingRows: [TableInfo] = []
        var sideObjectsBySchema: [String: [ExportObjectItem]] = [:]
        /// Every schema argument the builder asked about, in order, with nil for the connection's own.
        private(set) var requestedSchemas: [String?] = []
        private(set) var requestedSchemaSets: [[String]] = []
        private(set) var loadedContainers: [String] = []
        private(set) var loadRequests: [ExportObjectLoader.Request] = []

        init(
            schemas: [String] = [],
            databases: [String] = [],
            tablesBySchema: [String: [TableInfo]] = [:],
            flatTables: [TableInfo] = [],
            groupedTables: [CatalogName: [TableInfo]] = [:],
            databasesFailing: Set<String> = [],
            failsDatabaseList: Bool = false,
            listsSchemaSets: Bool = true,
            sideObjectsBySchema: [String: [ExportObjectItem]] = [:]
        ) {
            self.schemas = schemas
            self.databases = databases
            self.tablesBySchema = tablesBySchema
            self.flatTables = flatTables
            self.groupedTables = groupedTables
            self.databasesFailing = databasesFailing
            self.failsDatabaseList = failsDatabaseList
            self.listsSchemaSets = listsSchemaSets
            self.sideObjectsBySchema = sideObjectsBySchema
        }

        func loadRequest(for container: String) -> ExportObjectLoader.Request? {
            loadRequests.last { $0.containerName == container }
        }

        struct ReadFailure: Error {}

        func fetchSchemas() async throws -> [String] { schemas }

        func fetchDatabases() async throws -> [String] {
            if failsDatabaseList { throw ReadFailure() }
            return databases
        }

        func fetchTables(schema: String?) async throws -> [TableInfo] {
            requestedSchemas.append(schema)
            guard let schema else { return flatTables }
            if databasesFailing.contains(schema) { throw ReadFailure() }
            return tablesBySchema[schema] ?? []
        }

        func fetchTables(inSchemas schemas: [String]) async throws -> [TableInfo]? {
            requestedSchemaSets.append(schemas)
            guard listsSchemaSets else { return nil }
            let rows = schemas.flatMap { schema in
                (tablesBySchema[schema] ?? []).map {
                    TableInfo(name: $0.name, type: $0.type, rowCount: nil, schema: schema)
                }
            }
            return rows + extraListingRows
        }

        func fetchTablesGroupedByDatabase() async -> [CatalogName: [TableInfo]] { groupedTables }

        func loadObjects(request: ExportObjectLoader.Request, tables: [TableInfo]) async -> [ExportObjectItem] {
            loadedContainers.append(request.containerName)
            loadRequests.append(request)
            let tableItems = tables.map {
                ExportObjectItem(
                    name: $0.name,
                    databaseName: request.containerName,
                    kind: PluginExportObjectKind.from(tableType: $0.type.rawValue)
                )
            }
            let sideItems = (sideObjectsBySchema[request.containerName] ?? []).filter { request.kinds.contains($0.kind) }
            return tableItems + sideItems
        }

        func columnNames(table: String, schema: String?) async -> [String] { [] }
    }

    private static let schemaTypeId = "ExportTreeBuilderTestsSchemaEngine"
    private static let databaseTypeId = "ExportTreeBuilderTestsDatabaseEngine"

    private static func registerTypes() {
        for (typeId, grouping) in [
            (schemaTypeId, GroupingStrategy.bySchema),
            (databaseTypeId, GroupingStrategy.byDatabase),
        ] {
            let schema = PluginMetadataSnapshot.SchemaInfo(
                defaultSchemaName: "public",
                defaultGroupName: "main",
                tableEntityName: "Tables",
                containerEntityName: "Database",
                defaultPrimaryKeyColumn: nil,
                immutableColumns: [],
                systemDatabaseNames: [],
                systemSchemaNames: [],
                fileExtensions: [],
                databaseGroupingStrategy: grouping,
                structureColumnFields: [.name, .type]
            )
            let snapshot = PluginMetadataSnapshot(
                displayName: typeId, iconName: "cylinder", defaultPort: 1_234,
                requiresAuthentication: true, supportsForeignKeys: true, supportsSchemaEditing: true,
                isDownloadable: false, primaryUrlScheme: typeId.lowercased(), parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [], pathFieldRole: .database,
                supportsHealthMonitor: false, urlSchemes: [typeId.lowercased()], postConnectActions: [],
                brandColorHex: "#000000", queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .network, supportsDatabaseSwitching: true,
                capabilities: .defaults, schema: schema, editor: .defaults, connection: .defaults
            )
            PluginMetadataRegistry.shared.register(snapshot: snapshot, forTypeId: typeId)
        }
    }

    private static func builder(
        typeId: String,
        preselection: ExportPreselection,
        reader: FakeReader,
        database: String = "app",
        supportedObjectKinds: Set<PluginExportObjectKind> = [.table, .view],
        schemaFilter: Set<CatalogName> = [],
        pinnedSchemas: Set<CatalogName> = []
    ) -> ExportTreeBuilder {
        registerTypes()
        var connection = TestFixtures.makeConnection(database: database)
        connection.type = DatabaseType(rawValue: typeId)
        return ExportTreeBuilder(
            connection: connection,
            exportDatabaseName: database,
            preselection: preselection,
            supportedObjectKinds: supportedObjectKinds,
            schemaFilter: schemaFilter,
            pinnedSchemas: pinnedSchemas,
            reader: reader
        )
    }

    private static func makeTable(_ name: String) -> TableInfo {
        TableInfo(name: name, type: .table, rowCount: nil)
    }

    private static let sqlKinds: Set<PluginExportObjectKind> = [.table, .view, .routine, .sequence, .grant]

    private static func routine(_ name: String, in schema: String) -> ExportObjectItem {
        ExportObjectItem(name: name, databaseName: schema, kind: .routine)
    }

    private static func threeSchemaReader(listsSchemaSets: Bool = true) -> FakeReader {
        FakeReader(
            schemas: ["public", "archive", "reporting"],
            tablesBySchema: [
                "public": [makeTable("users")],
                "archive": [makeTable("old")],
                "reporting": [makeTable("orders")],
            ],
            listsSchemaSets: listsSchemaSets
        )
    }

    @Test("The tables of every shown schema come from one listing")
    func shownSchemasShareOneListing() async throws {
        let reader = Self.threeSchemaReader()
        let builder = Self.builder(typeId: Self.schemaTypeId, preselection: .tables(names: [], scope: nil), reader: reader)

        let items = try await builder.build(priorRows: [:])

        #expect(reader.requestedSchemaSets == [["public", "archive", "reporting"]])
        #expect(reader.requestedSchemas.isEmpty)
        #expect(items.first { $0.name == "archive" }?.objects.map(\.name) == ["old"])
        #expect(items.first { $0.name == "reporting" }?.objects.map(\.name) == ["orders"])
    }

    @Test("An engine with no set listing is read schema by schema")
    func engineWithoutSetListingReadsPerSchema() async throws {
        let reader = Self.threeSchemaReader(listsSchemaSets: false)
        let builder = Self.builder(typeId: Self.schemaTypeId, preselection: .tables(names: [], scope: nil), reader: reader)

        let items = try await builder.build(priorRows: [:])

        #expect(reader.requestedSchemas == ["public", "archive", "reporting"])
        #expect(items.map(\.name) == ["public", "archive", "reporting"])
    }

    @Test("A schema the filter hides is neither listed nor read")
    func filteredSchemaIsNotRead() async throws {
        let reader = FakeReader(
            schemas: ["public", "legacy", "reporting"],
            tablesBySchema: [
                "public": [Self.makeTable("users")],
                "legacy": [Self.makeTable("old")],
                "reporting": [Self.makeTable("orders")],
            ]
        )
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader,
            schemaFilter: ["reporting"]
        )

        let items = try await builder.build(priorRows: [:])

        #expect(reader.requestedSchemaSets == [["public", "reporting"]])
        #expect(!reader.loadedContainers.contains("legacy"))
        #expect(items.map(\.name) == ["public", "reporting"])
    }

    @Test("A schema the dialog was asked about is shown even when the filter leaves it out")
    func askedAboutSchemasIgnoreTheFilter() async throws {
        let schemas = ["public", "sales", "saved", "legacy"]
        let reader = FakeReader(
            schemas: schemas,
            tablesBySchema: Dictionary(uniqueKeysWithValues: schemas.map { ($0, [Self.makeTable("t_\($0)")]) })
        )
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: ["t_sales"], scope: .schema(database: "app", schema: "sales")),
            reader: reader,
            schemaFilter: ["reporting"],
            pinnedSchemas: ["saved"]
        )

        let items = try await builder.build(priorRows: [:])

        #expect(items.map(\.name) == ["public", "sales", "saved"])
    }

    @Test("A schema a container preselection names is shown even when the filter leaves it out")
    func preselectedContainerIgnoresTheFilter() async throws {
        let reader = Self.threeSchemaReader()
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .containers([.schema(database: "app", schema: "archive")]),
            reader: reader,
            schemaFilter: ["reporting"]
        )

        let items = try await builder.build(priorRows: [:])

        #expect(items.map(\.name) == ["public", "archive", "reporting"])
        #expect(items.first { $0.name == "archive" }?.objects.allSatisfy { $0.isSelected } == true)
    }

    @Test("A listing row with no schema, or one outside the shown set, is ignored")
    func strayListingRowsAreIgnored() async throws {
        let reader = Self.threeSchemaReader()
        reader.extraListingRows = [
            TableInfo(name: "orphan", type: .table, rowCount: nil),
            TableInfo(name: "elsewhere", type: .table, rowCount: nil, schema: "other"),
        ]
        let builder = Self.builder(typeId: Self.schemaTypeId, preselection: .tables(names: [], scope: nil), reader: reader)

        let items = try await builder.build(priorRows: [:])
        let names = items.flatMap { $0.objects.map(\.name) }

        #expect(Set(names) == ["users", "old", "orders"])
        #expect(!items.contains { $0.name == "other" })
    }

    @Test("A schema that opens collapsed lists its tables and reads no other kind")
    func collapsedSchemaReadsNoSideKinds() async throws {
        let reader = Self.threeSchemaReader()
        reader.sideObjectsBySchema = [
            "public": [Self.routine("touch", in: "public")],
            "archive": [Self.routine("purge", in: "archive")],
        ]
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader,
            supportedObjectKinds: Self.sqlKinds
        )

        let items = try await builder.build(priorRows: [:])
        let archive = try #require(items.first { $0.name == "archive" })
        let publicSchema = try #require(items.first { $0.name == "public" })

        #expect(reader.loadRequest(for: "archive")?.kinds == [.table, .view])
        #expect(archive.unloadedKinds == [.routine, .sequence])
        #expect(archive.objects.map(\.name) == ["old"])
        #expect(reader.loadRequest(for: "public")?.kinds.contains(.routine) == true)
        #expect(publicSchema.unloadedKinds.isEmpty)
        #expect(publicSchema.objects.map(\.name) == ["users", "touch"])
    }

    @Test("A schema with no tables stays listed while its other kinds are unread")
    func tableLessSchemaStaysListedWhileUnread() async throws {
        let reader = FakeReader(
            schemas: ["public", "functions_only"],
            tablesBySchema: ["public": [Self.makeTable("users")]]
        )
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader,
            supportedObjectKinds: Self.sqlKinds
        )

        let items = try await builder.build(priorRows: [:])
        let functionsOnly = try #require(items.first { $0.name == "functions_only" })

        #expect(functionsOnly.objects.isEmpty)
        #expect(functionsOnly.hasUnloadedObjects)
    }

    @Test("Reading a collapsed schema's other kinds reads that one container")
    func loadingUnreadKindsReadsOneContainer() async throws {
        let reader = Self.threeSchemaReader()
        reader.sideObjectsBySchema = ["archive": [Self.routine("purge", in: "archive")]]
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader,
            supportedObjectKinds: Self.sqlKinds
        )
        let items = try await builder.build(priorRows: [:])
        let archive = try #require(items.first { $0.name == "archive" })
        let requestsBefore = reader.loadRequests.count

        let loaded = await builder.loadUnloadedObjects(of: archive)

        #expect(reader.loadRequests.count == requestsBefore + 1)
        #expect(reader.loadRequests.last?.containerName == "archive")
        #expect(reader.loadRequests.last?.kinds == [.routine, .sequence])
        #expect(loaded.map(\.name) == ["purge"])
    }

    @Test("A routine's own kind survives the rebuild the tree makes of every row")
    func routineKindSurvivesTheTreeBuild() async throws {
        let reader = Self.threeSchemaReader()
        reader.sideObjectsBySchema = ["archive": [
            ExportObjectItem(name: "purge", databaseName: "archive", kind: .routine, routineKind: .procedure)
        ]]
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .containers([.database("app")]),
            reader: reader,
            supportedObjectKinds: Self.sqlKinds
        )

        let items = try await builder.build(priorRows: [:])
        let purge = items.first { $0.name == "archive" }?.objects.first { $0.name == "purge" }

        #expect(purge?.routineKind == .procedure)
    }

    @Test("Exporting a whole database reads every kind of every schema in it")
    func wholeDatabaseExportReadsEveryKind() async throws {
        let reader = Self.threeSchemaReader()
        reader.sideObjectsBySchema = ["archive": [Self.routine("purge", in: "archive")]]
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .containers([.database("app")]),
            reader: reader,
            supportedObjectKinds: Self.sqlKinds,
            schemaFilter: ["reporting"]
        )

        let items = try await builder.build(priorRows: [:])
        let archive = try #require(items.first { $0.name == "archive" })

        #expect(items.map(\.name) == ["public", "archive", "reporting"])
        #expect(items.allSatisfy { !$0.hasUnloadedObjects })
        #expect(archive.objects.map(\.name) == ["old", "purge"])
        #expect(archive.objects.allSatisfy { $0.isSelected })
    }

    @Test("A reload reads in full a schema where a routine was selected")
    func reloadKeepsSelectedSideObjects() async throws {
        let reader = Self.threeSchemaReader()
        reader.sideObjectsBySchema = ["archive": [Self.routine("purge", in: "archive")]]
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader,
            supportedObjectKinds: Self.sqlKinds
        )
        var before = try await builder.build(priorRows: [:])
        let archiveIndex = try #require(before.firstIndex { $0.name == "archive" })
        before[archiveIndex] = before[archiveIndex].mergingLoadedObjects([Self.routine("purge", in: "archive")])
        let routineIndex = try #require(before[archiveIndex].objects.firstIndex { $0.kind == .routine })
        before[archiveIndex].objects[routineIndex].isSelected = true

        let after = try await builder.build(priorRows: ExportTreeBuilder.snapshots(of: before))
        let archive = try #require(after.first { $0.name == "archive" })

        #expect(!archive.hasUnloadedObjects)
        #expect(archive.objects.first { $0.name == "purge" }?.isSelected == true)
    }

    @Test("A reload keeps a table's row scope, so a format round trip cannot widen what it exports")
    func reloadKeepsRowScope() async throws {
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: Self.threeSchemaReader(),
            supportedObjectKinds: Self.sqlKinds
        )
        var before = try await builder.build(priorRows: [:])
        let databaseIndex = try #require(before.firstIndex { !$0.objects.isEmpty })
        let scope = PluginExportRowScope(filter: "total > 10", rowLimit: 5)
        before[databaseIndex].objects[0].rowScope = scope
        let name = before[databaseIndex].objects[0].name

        let after = try await builder.build(priorRows: ExportTreeBuilder.snapshots(of: before))

        let restored = try #require(after.first { $0.name == before[databaseIndex].name }?.objects.first { $0.name == name })
        #expect(restored.rowScope == scope)
    }

    @Test("A schema holding the preselected table is expanded even when it is not the default one")
    func preselectedSchemaExpands() async throws {
        let reader = FakeReader(
            schemas: ["public", "reporting"],
            tablesBySchema: ["public": [Self.makeTable("users")], "reporting": [Self.makeTable("orders")]]
        )
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: ["orders"], scope: .schema(database: "app", schema: "reporting")),
            reader: reader
        )

        let items = try await builder.build(priorRows: [:])
        let reporting = try #require(items.first { $0.name == "reporting" })

        #expect(reporting.isExpanded)
        #expect(reporting.objects.first { $0.name == "orders" }?.isSelected == true)
    }

    @Test("Same-named tables picked in two schemas are ticked there, and nowhere else")
    func sameNamedTablesOfTwoSchemas() async throws {
        let orders = [Self.makeTable("orders")]
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(PreselectedTables(Set(["sales", "audit"].map {
                PreselectedTable(name: "orders", scope: .schema(database: "app", schema: $0))
            }))),
            reader: FakeReader(
                schemas: ["public", "sales", "audit", "archive"],
                tablesBySchema: ["public": orders, "sales": orders, "audit": orders, "archive": orders]
            )
        )

        let items = try await builder.build(priorRows: [:])
        let ticked = items.filter { $0.objects.contains(where: \.isSelected) }

        #expect(ticked.map(\.name) == ["audit", "sales"])
        #expect(ticked.allSatisfy { $0.isExpanded })
    }

    @Test("Same-named tables picked in two databases are ticked there, and nowhere else")
    func sameNamedTablesOfTwoDatabases() async throws {
        let orders = [Self.makeTable("orders")]
        let builder = Self.builder(
            typeId: Self.databaseTypeId,
            preselection: .tables(PreselectedTables(Set(["staging", "archive"].map {
                PreselectedTable(name: "orders", scope: .database($0))
            }))),
            reader: FakeReader(
                databases: ["app", "staging", "archive"],
                tablesBySchema: ["app": orders, "staging": orders, "archive": orders]
            )
        )

        let items = try await builder.build(priorRows: [:])
        let ticked = items.filter { $0.objects.contains(where: \.isSelected) }

        #expect(ticked.map(\.name) == ["archive", "staging"])
        #expect(ticked.allSatisfy { $0.isExpanded })
    }

    @Test("The default schema sorts first whatever the server returned")
    func defaultSchemaSortsFirst() async throws {
        let reader = FakeReader(
            schemas: ["reporting", "archive", "public"],
            tablesBySchema: [
                "public": [Self.makeTable("users")],
                "reporting": [Self.makeTable("orders")],
                "archive": [Self.makeTable("old")],
            ]
        )
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader
        )

        let items = try await builder.build(priorRows: [:])

        #expect(items.map(\.name) == ["public", "archive", "reporting"])
    }

    @Test("A container the format can read nothing from is left out of the tree")
    func emptyContainersAreDropped() async throws {
        let reader = FakeReader(
            schemas: ["public", "empty"],
            tablesBySchema: ["public": [Self.makeTable("users")], "empty": []]
        )
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader
        )

        let items = try await builder.build(priorRows: [:])

        #expect(items.map(\.name) == ["public"])
    }

    @Test("A reload carries each row's checkboxes over instead of re-reading the preselection")
    func priorRowsSurviveAReload() async throws {
        let reader = FakeReader(
            schemas: ["public"],
            tablesBySchema: ["public": [Self.makeTable("users"), Self.makeTable("orders")]]
        )
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: ["users"], scope: .schema(database: "app", schema: "public")),
            reader: reader
        )

        var first = try await builder.build(priorRows: [:])
        #expect(first.first?.objects.first { $0.name == "users" }?.isSelected == true)
        #expect(first.first?.objects.first { $0.name == "orders" }?.isSelected == false)

        first[0].objects = first[0].objects.map { object in
            var updated = object
            updated.isSelected = object.name == "orders"
            return updated
        }

        let second = try await builder.build(priorRows: ExportTreeBuilder.snapshots(of: first))
        let objects = try #require(second.first?.objects)

        #expect(objects.first { $0.name == "users" }?.isSelected == false)
        #expect(objects.first { $0.name == "orders" }?.isSelected == true)
    }

    private static let composedSchema = "caf\u{E9}"
    private static let decomposedSchema = "cafe\u{301}"

    private static func section(_ name: String, in items: [ExportDatabaseItem]) throws -> ExportDatabaseItem {
        try #require(items.first { $0.name.utf8.elementsEqual(name.utf8) })
    }

    private static func twinSchemaReader(composed: String, decomposed: String) -> FakeReader {
        let reader = FakeReader(schemas: [composedSchema, decomposedSchema])
        reader.extraListingRows = [
            TableInfo(name: composed, type: .view, rowCount: nil, schema: composedSchema),
            TableInfo(name: decomposed, type: .view, rowCount: nil, schema: decomposedSchema),
        ]
        return reader
    }

    @Test("Two schemas whose names differ only in Unicode form each list their own objects")
    func twinSchemasKeepTheirOwnObjects() async throws {
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: Self.twinSchemaReader(composed: "v", decomposed: "w")
        )

        let items = try await builder.build(priorRows: [:])

        #expect(try Self.section(Self.composedSchema, in: items).objects.map(\.name) == ["v"])
        #expect(try Self.section(Self.decomposedSchema, in: items).objects.map(\.name) == ["w"])
    }

    @Test("A reload keeps the checkboxes of one twin schema apart from the other's")
    func twinSchemasKeepTheirOwnCheckboxes() async throws {
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: Self.twinSchemaReader(composed: "v", decomposed: "v")
        )
        var first = try await builder.build(priorRows: [:])
        let composedIndex = try #require(first.firstIndex { $0.name.utf8.elementsEqual(Self.composedSchema.utf8) })
        first[composedIndex].objects[0].isSelected = true

        let second = try await builder.build(priorRows: ExportTreeBuilder.snapshots(of: first))

        #expect(try Self.section(Self.composedSchema, in: second).objects.map(\.isSelected) == [true])
        #expect(try Self.section(Self.decomposedSchema, in: second).objects.map(\.isSelected) == [false])
    }

    @Test("Two saved schemas whose names differ only in Unicode form both stay listed under a filter that hides them")
    func pinnedTwinSchemasBothSurviveTheFilter() async throws {
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: Self.twinSchemaReader(composed: "v", decomposed: "w"),
            schemaFilter: ["reporting"],
            pinnedSchemas: Set([Self.composedSchema, Self.decomposedSchema].map { CatalogName($0) })
        )

        let items = try await builder.build(priorRows: [:])

        #expect(items.count == 2)
        #expect(try Self.section(Self.composedSchema, in: items).objects.map(\.name) == ["v"])
        #expect(try Self.section(Self.decomposedSchema, in: items).objects.map(\.name) == ["w"])
    }

    @Test("A schema filter that keeps one twin schema hides the other")
    func schemaFilterKeepsOnlyItsSpelling() async throws {
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: Self.twinSchemaReader(composed: "v", decomposed: "w"),
            schemaFilter: [CatalogName(Self.composedSchema)]
        )

        let items = try await builder.build(priorRows: [:])

        #expect(items.map { Array($0.name.utf8) } == [Array(Self.composedSchema.utf8)])
    }

    @Test("A database-grouped catalog read keeps twin databases apart")
    func twinDatabasesKeepTheirOwnTables() async throws {
        let reader = FakeReader(
            databases: [Self.composedSchema, Self.decomposedSchema],
            groupedTables: [
                CatalogName(Self.composedSchema): [Self.makeTable("v")],
                CatalogName(Self.decomposedSchema): [Self.makeTable("w")],
            ]
        )
        let builder = Self.builder(typeId: Self.databaseTypeId, preselection: .tables(names: [], scope: nil), reader: reader)

        let items = try await builder.build(priorRows: [:])

        #expect(try Self.section(Self.composedSchema, in: items).objects.map(\.name) == ["v"])
        #expect(try Self.section(Self.decomposedSchema, in: items).objects.map(\.name) == ["w"])
    }

    @Test("A preselected schema ticks only itself, not its twin in another Unicode form")
    func preselectedSchemaSkipsItsTwin() async throws {
        let builder = Self.builder(
            typeId: Self.schemaTypeId,
            preselection: .containers([.schema(database: "app", schema: Self.composedSchema)]),
            reader: Self.twinSchemaReader(composed: "v", decomposed: "w")
        )

        let items = try await builder.build(priorRows: [:])

        #expect(try Self.section(Self.composedSchema, in: items).objects.map(\.isSelected) == [true])
        #expect(try Self.section(Self.decomposedSchema, in: items).objects.map(\.isSelected) == [false])
    }

    @Test("Only the connection's own database takes server-wide routines, as it takes principals")
    func serverWideRoutinesListUnderOneDatabase() async throws {
        let reader = FakeReader(
            databases: ["app", "logs"],
            groupedTables: ["app": [Self.makeTable("users")], "logs": [Self.makeTable("events")]]
        )
        let builder = Self.builder(
            typeId: Self.databaseTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader,
            supportedObjectKinds: Self.sqlKinds
        )

        _ = try await builder.build(priorRows: [:])

        #expect(reader.loadRequest(for: "app")?.offersServerWideRoutines == true)
        #expect(reader.loadRequest(for: "logs")?.offersServerWideRoutines == false)
    }

    @Test("A routine and a table sharing one name keep their own checkboxes")
    func snapshotKeyIsPerKind() {
        let table = ExportTreeBuilder.snapshotKey(container: "public", object: "audit", kind: .table)
        let routine = ExportTreeBuilder.snapshotKey(container: "public", object: "audit", kind: .routine)

        #expect(table != routine)
    }

    @Test("A reload keeps apart rows a joined key would merge: dotted names, overloads, two tables' triggers")
    func snapshotsKeepTwinRowsApart() {
        let items = [
            ExportDatabaseItem(name: "a.table.b", objects: [
                ExportObjectItem(name: "c", kind: .table, isSelected: true),
            ]),
            ExportDatabaseItem(name: "a", objects: [
                ExportObjectItem(name: "b.table.c", kind: .table),
                ExportObjectItem(name: "f", kind: .routine, identity: "(integer)", routineKind: .function, isSelected: true),
                ExportObjectItem(name: "f", kind: .routine, identity: "(text)", routineKind: .function),
                ExportObjectItem(name: "audit", kind: .trigger, parentTable: "orders", isSelected: true),
                ExportObjectItem(name: "audit", kind: .trigger, parentTable: "users"),
            ]),
        ]

        let snapshots = ExportTreeBuilder.snapshots(of: items)

        #expect(snapshots.count == 6)
        #expect(snapshots.values.filter(\.isSelected).count == 3)
    }

    @Test("The connection's own database sorts first on a database-grouped engine")
    func currentDatabaseSortsFirst() async throws {
        let reader = FakeReader(
            databases: ["archive", "app", "staging"],
            groupedTables: [
                "app": [Self.makeTable("users")],
                "archive": [Self.makeTable("old")],
                "staging": [Self.makeTable("draft")],
            ]
        )
        let builder = Self.builder(
            typeId: Self.databaseTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader
        )

        let items = try await builder.build(priorRows: [:])

        #expect(items.map(\.name) == ["app", "archive", "staging"])
        #expect(items.first?.isExpanded == true)
    }

    @Test("A file database's row shows its file name and keeps its path as the container")
    func fileDatabaseRowShowsItsFileName() async throws {
        let builder = Self.builder(
            typeId: DatabaseType.sqlite.rawValue,
            preselection: .tables(names: ["orders"], scope: nil),
            reader: FakeReader(flatTables: [Self.makeTable("orders")]),
            database: "/path/to/shop.sqlite"
        )

        let items = try await builder.build(priorRows: [:])

        #expect(items.map(\.name) == ["/path/to/shop.sqlite"])
        #expect(items.map(\.title) == ["shop.sqlite"])
        #expect(items.first?.objects.first?.isSelected == true)
    }

    /// The catalog read is one query for every database, and no engine has to answer it: it throws on
    /// Kafka and Cassandra, and a MySQL proxy answers it from its own backend rather than from the
    /// databases it publishes, so a database it did not describe is read from the driver instead.
    @Test("A database the catalog read did not describe is read from the driver")
    func undescribedDatabaseIsReadFromTheDriver() async throws {
        let reader = FakeReader(
            databases: ["app", "archive"],
            tablesBySchema: ["archive": [Self.makeTable("old")]],
            groupedTables: ["app": [Self.makeTable("users")]]
        )
        let builder = Self.builder(
            typeId: Self.databaseTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader
        )

        let items = try await builder.build(priorRows: [:])

        #expect(reader.requestedSchemas == ["archive"])
        #expect(items.first { $0.name == "archive" }?.objects.map(\.name) == ["old"])
        #expect(items.first { $0.name == "app" }?.objects.map(\.name) == ["users"])
    }

    /// A MySQL account that lists a database it cannot open gets the server's refusal for that one
    /// database. The rest of the tree is still what the user came to export.
    @Test("A database the account cannot read is left out instead of failing the dialog")
    func unreadableDatabaseIsLeftOut() async throws {
        let reader = FakeReader(
            databases: ["app", "mysql", "staging"],
            tablesBySchema: ["staging": [Self.makeTable("draft")]],
            flatTables: [Self.makeTable("users")],
            databasesFailing: ["mysql"]
        )
        let builder = Self.builder(
            typeId: Self.databaseTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader
        )

        let items = try await builder.build(priorRows: [:])

        #expect(items.map(\.name) == ["app", "staging"])
        #expect(reader.loadedContainers.contains("mysql"))
    }

    /// The connection's own database is read the way every other read of it is, through the driver's
    /// current one, so a driver that answers only about the database it is on still answers.
    @Test("The connection's own database is read without naming it")
    func currentDatabaseIsReadWithoutASchema() async throws {
        let reader = FakeReader(
            databases: ["app"],
            flatTables: [Self.makeTable("users")]
        )
        let builder = Self.builder(
            typeId: Self.databaseTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader
        )

        _ = try await builder.build(priorRows: [:])

        #expect(reader.requestedSchemas == [nil])
    }

    /// The builder decides no kind of its own: whatever the listing said an object is, is what the
    /// tree row carries. What the catalog read's own type strings map to is pinned separately by
    /// `ExportCatalogTableTypeTests`.
    @Test("The builder carries an object's kind through unchanged")
    func kindsSurviveTheTreeBuild() async throws {
        let reader = FakeReader(
            databases: ["app"],
            flatTables: [
                TableInfo(name: "orders", type: .partitionedTable, rowCount: nil),
                TableInfo(name: "recent", type: .view, rowCount: nil),
            ]
        )
        let builder = Self.builder(
            typeId: Self.databaseTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader
        )

        let items = try await builder.build(priorRows: [:])
        let objects = try #require(items.first?.objects)

        #expect(objects.first { $0.name == "orders" }?.kind == .table)
        #expect(objects.first { $0.name == "recent" }?.kind == .view)
    }

    @Test("A failed database list still fails the dialog")
    func failedDatabaseListFails() async {
        let reader = FakeReader(failsDatabaseList: true)
        let builder = Self.builder(
            typeId: Self.databaseTypeId,
            preselection: .tables(names: [], scope: nil),
            reader: reader
        )

        await #expect(throws: (any Error).self) {
            _ = try await builder.build(priorRows: [:])
        }
    }
}

/// What the export dialog's own `information_schema.TABLES` read makes of each `TABLE_TYPE` it can
/// be answered with. The read builds a driver of its own, so no test reaches it through
/// `ExportMetadataReading`; the mapping is pinned here and the reader has nothing else to decide.
struct ExportCatalogTableTypeTests {
    /// Measured on MySQL 8.4.11 and MariaDB 11.4.13: every one of `information_schema`'s 78 and 82
    /// objects is `SYSTEM VIEW`. Read as a system table, `PluginExportObjectKind.from` answers
    /// `.table`, which turns Structure, Drop and Data on and dumps `information_schema.COLUMNS` row
    /// by row.
    @Test("A system view exports as a view")
    func systemViewIsAView() {
        let decoded = ExportCatalogTableType.decode("SYSTEM VIEW")
        #expect(decoded == .view)
        #expect(PluginExportObjectKind.from(tableType: decoded.rawValue) == .view)
    }

    /// A system table that is not a view holds rows of its own, so it stays a table.
    @Test("A system table stays a table")
    func systemTableStaysATable() {
        let decoded = ExportCatalogTableType.decode("SYSTEM TABLE")
        #expect(decoded == .systemTable)
        #expect(PluginExportObjectKind.from(tableType: decoded.rawValue) == .table)
    }

    @Test("The ordinary spellings keep the driver's own mapping")
    func knownSpellingsMapThroughTheDriverVocabulary() {
        let cases: [(declared: String, expected: TableInfo.TableType)] = [
            ("BASE TABLE", .table),
            ("VIEW", .view),
            ("MATERIALIZED VIEW", .materializedView),
            ("FOREIGN TABLE", .foreignTable),
            ("PARTITIONED TABLE", .partitionedTable),
            ("SEQUENCE", .sequence),
        ]
        for testCase in cases {
            #expect(ExportCatalogTableType.decode(testCase.declared) == testCase.expected, "\(testCase.declared)")
        }
    }

    /// A spelling this app has never seen is exported as a table rather than dropped from the tree,
    /// so an engine that grows a type is still exportable.
    @Test("An unknown spelling falls back to a table")
    func unknownSpellingIsATable() {
        #expect(ExportCatalogTableType.decode("QUANTUM TABLE") == .table)
        #expect(ExportCatalogTableType.decode("") == .table)
    }
}
