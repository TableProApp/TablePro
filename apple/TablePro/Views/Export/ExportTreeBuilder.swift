//
//  ExportTreeBuilder.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit

/// The metadata reads the export tree is built from.
///
/// It exists so the tree can be built without a server. The dialog owned this logic inline, which
/// made every rule below reachable only by opening a real connection and clicking Export, so none
/// of it had a test.
@MainActor
protocol ExportMetadataReading {
    func fetchSchemas() async throws -> [String]
    func fetchDatabases() async throws -> [String]
    func fetchTables(schema: String?) async throws -> [TableInfo]
    func fetchTables(inSchemas schemas: [String]) async throws -> [TableInfo]?
    func fetchTablesGroupedByDatabase() async -> [CatalogName: [TableInfo]]
    func loadObjects(request: ExportObjectLoader.Request, tables: [TableInfo]) async -> [ExportObjectItem]
    func columnNames(table: String, schema: String?) async -> [String]
}

/// What the export tree calls a raw `information_schema.TABLES` row.
///
/// The driver's vocabulary with one deliberate difference. `SYSTEM VIEW` is a system table to the
/// sidebar, which groups it with the catalog and withholds a drop, but `PluginExportObjectKind`
/// reads `.systemTable` as a table that carries rows: MySQL's `information_schema` entries then
/// export as `CREATE TABLE` plus a `SELECT *` of the catalog, where a view exports as its
/// definition. So a view stays a view at this boundary, and nothing about the sidebar changes.
nonisolated internal enum ExportCatalogTableType {
    internal static func decode(_ declaredType: String) -> TableInfo.TableType {
        let kind = PluginDriverAdapter.mapPluginTableType(declaredType) ?? .table
        guard kind == .systemTable, declaredType.lowercased().contains("view") else { return kind }
        return .view
    }
}

/// Reads through the connection's metadata route.
///
/// Every list in the export dialog reads from the database it will export from, not from wherever
/// the sidebar happens to be browsing. Those were the same connection until a container in another
/// database could be exported, and then the dialog listed one database's schemas while the export
/// scope pointed at another.
@MainActor
struct ExportDriverMetadataReader: ExportMetadataReading {
    private static let logger = Logger(subsystem: "com.TablePro", category: "ExportDialog")

    let scope: DatabaseScope?

    private func withDriver<T: Sendable>(
        workload: MetadataConnectionPool.Workload = .bulk,
        _ body: @Sendable @escaping (DatabaseDriver) async throws -> T
    ) async throws -> T {
        guard let scope else { throw ExportError.notConnected }
        return try await DatabaseManager.shared.withMetadataDriver(scope: scope, workload: workload, body)
    }

    func fetchSchemas() async throws -> [String] {
        try await withDriver { try await $0.fetchSchemas() }
    }

    func fetchDatabases() async throws -> [String] {
        try await withDriver { try await $0.fetchDatabases() }
    }

    func fetchTables(schema: String?) async throws -> [TableInfo] {
        try await withDriver { try await $0.fetchTables(schema: schema) }
    }

    func fetchTables(inSchemas schemas: [String]) async throws -> [TableInfo]? {
        try await withDriver { try await $0.fetchTables(inSchemas: schemas) }
    }

    /// One server-wide read that describes every database at once, where the engine has a catalog
    /// that answers it. It is an optimization and never the last word: the tree asks the driver
    /// about any database this read did not describe.
    ///
    /// Engines with no `information_schema` refuse the statement outright (Kafka answers
    /// "Unexpected TABLE_NAME in a CONSUME statement"), and a MySQL proxy answers it from its own
    /// backend rather than from the databases it publishes: measured, DBLE returns no rows at all,
    /// MyCat refuses it with 3000, and ShardingSphere-Proxy answers one data source's physical
    /// catalog, whose names are not the logical ones. All of those come back as nothing described.
    func fetchTablesGroupedByDatabase() async -> [CatalogName: [TableInfo]] {
        do {
            return try await withDriver { driver in
                let query = """
                    SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE
                    FROM information_schema.TABLES
                    ORDER BY TABLE_NAME
                    """
                let result = try await driver.execute(query: query)

                var grouped: [CatalogName: [TableInfo]] = [:]
                for row in result.rows {
                    guard row.count >= 2,
                          let rowSchema = row[0].asText,
                          let name = row[1].asText else {
                        continue
                    }
                    let declaredType = row.count > 2 ? (row[2].asText ?? "BASE TABLE") : "BASE TABLE"
                    grouped[CatalogName(rowSchema), default: []].append(
                        TableInfo(name: name, type: ExportCatalogTableType.decode(declaredType), rowCount: nil)
                    )
                }
                return grouped
            }
        } catch {
            Self.logger.warning("Export catalog read failed: \(error.publicLogShape, privacy: .public)")
            return [:]
        }
    }

    func loadObjects(request: ExportObjectLoader.Request, tables: [TableInfo]) async -> [ExportObjectItem] {
        do {
            return try await withDriver { driver in
                await ExportObjectLoader.loadObjects(request: request, tables: tables, driver: driver)
            }
        } catch {
            Self.logger.warning("Failed to load export objects: \(error.localizedDescription)")
            return []
        }
    }

    /// The column names the row-scope popover offers. Read on demand, because a tree of forty
    /// tables would otherwise pay for forty column lists nobody opens.
    func columnNames(table: String, schema: String?) async -> [String] {
        do {
            return try await withDriver(workload: .interactive) { driver in
                guard let pluginDriver = driver.plugin else { return [] }
                return try await pluginDriver.fetchColumns(table: table, schema: schema).map(\.name)
            }
        } catch {
            Self.logger.warning("Failed to read columns for the export scope: \(error.localizedDescription)")
            return []
        }
    }
}

/// What a row's checkboxes were before a reload.
struct ExportRowSnapshot {
    let container: String
    let kind: PluginExportObjectKind
    let isSelected: Bool
    let optionValues: [Bool]
    var rowScope: PluginExportRowScope = .unrestricted
}

/// Builds the export dialog's container tree.
///
/// Pure orchestration over `ExportMetadataReading`: given a connection, the kinds the chosen format
/// can write, and what the caller preselected, it answers with the tree and nothing else. Where the
/// driver comes from, and every rule about metadata routing that goes with it, belongs to the
/// reader.
@MainActor
struct ExportTreeBuilder {
    private static let logger = Logger(subsystem: "com.TablePro", category: "ExportDialog")

    let connection: DatabaseConnection
    let exportDatabaseName: String
    let preselection: ExportPreselection
    let supportedObjectKinds: Set<PluginExportObjectKind>
    // The sidebar's schema filter, empty for none. A schema-grouped tree lists only these, the schemas the dialog was
    // asked about and `pinnedSchemas`.
    let schemaFilter: Set<CatalogName>
    let pinnedSchemas: Set<CatalogName>
    let reader: any ExportMetadataReading

    /// What one table listing answers. A schema the tree opens collapsed reads only these until it
    /// is expanded or ticked.
    static let listedKinds: Set<PluginExportObjectKind> = [.table, .view, .materializedView, .foreignTable]

    // Keyed by kind, signature and parent too, so a routine and a table that share a name, two overloads or two
    // tables' triggers do not inherit each other's checkboxes when the format changes and the tree reloads.
    static func snapshotKey(container: String, object: String, kind: PluginExportObjectKind) -> ExportObjectKey {
        ExportObjectKey(
            container: container, kind: kind.rawValue, name: object, routineKind: nil, identity: nil, parentTable: nil)
    }

    static func snapshots(of items: [ExportDatabaseItem]) -> [ExportObjectKey: ExportRowSnapshot] {
        var snapshots: [ExportObjectKey: ExportRowSnapshot] = [:]
        for database in items {
            for object in database.objects {
                snapshots[ExportObjectKey(container: database.name, object: object)] =
                    ExportRowSnapshot(
                        container: database.name,
                        kind: object.kind,
                        isSelected: object.isSelected,
                        optionValues: object.optionValues,
                        rowScope: object.rowScope
                    )
            }
        }
        return snapshots
    }

    func build(priorRows: [ExportObjectKey: ExportRowSnapshot]) async throws -> [ExportDatabaseItem] {
        let dbType = connection.type
        switch PluginManager.shared.databaseGroupingStrategy(for: dbType) {
        case .bySchema, .hierarchicalSchema:
            return try await buildBySchema(dbType: dbType, priorRows: priorRows)
        case .flat:
            let fallbackName = PluginManager.shared.defaultGroupName(for: dbType)
            let name = connection.database.isEmpty ? fallbackName : connection.database
            guard let item = try await buildFlatDatabaseItem(name: name, priorRows: priorRows) else { return [] }
            return [item]
        case .byDatabase:
            return try await buildByDatabase(priorRows: priorRows)
        }
    }

    private func buildBySchema(
        dbType: DatabaseType,
        priorRows: [ExportObjectKey: ExportRowSnapshot]
    ) async throws -> [ExportDatabaseItem] {
        let defaultSchema = PluginManager.shared.defaultSchemaName(for: dbType)
        let shown = try await reader.fetchSchemas().filter { isShown($0, defaultSchema: defaultSchema) }
        let tablesBySchema = try await tables(inSchemas: shown)
        let selectedSideKindContainers = Set(
            priorRows.values
                .filter { $0.isSelected && !Self.listedKinds.contains($0.kind) }
                .map { CatalogName($0.container) }
        )
        var items: [ExportDatabaseItem] = []
        for schema in shown {
            let isDefaultSchema = schema.caseInsensitiveCompare(defaultSchema) == .orderedSame
            /// The preselected table's own schema opens too. `isDefaultSchema` cannot carry
            /// that: it is "" on the five engines that hang tables off schemas, so every
            /// section stayed shut and a correctly ticked row read as nothing selected.
            let opensExpanded = isDefaultSchema
                || preselectionNames(schema)
            let readsEveryKind = opensExpanded
                || selectsWholeSchema(schema)
                || selectedSideKindContainers.contains(CatalogName(schema))
            let unloadedKinds: Set<PluginExportObjectKind> = readsEveryKind
                ? []
                : supportedObjectKinds.subtracting(Self.listedKinds).subtracting([.grant])
            let loaded = await loadObjects(
                containerName: schema,
                schema: schema,
                tables: tablesBySchema[CatalogName(schema)] ?? [],
                includesPrincipals: isDefaultSchema,
                excluding: unloadedKinds
            )
            let objectItems = loaded.map { object in
                restoring(
                    object,
                    priorRows: priorRows,
                    container: schema,
                    containerRef: .schema(database: exportDatabaseName, schema: schema),
                    isCurrentContainer: isDefaultSchema
                )
            }
            guard !objectItems.isEmpty || !unloadedKinds.isEmpty else { continue }
            items.append(ExportDatabaseItem(
                name: schema,
                objects: objectItems,
                isExpanded: opensExpanded,
                unloadedKinds: unloadedKinds
            ))
        }
        items.sort { item1, item2 in
            if item1.name.caseInsensitiveCompare(defaultSchema) == .orderedSame { return true }
            if item2.name.caseInsensitiveCompare(defaultSchema) == .orderedSame { return false }
            return item1.name < item2.name
        }
        return items
    }

    private func buildByDatabase(priorRows: [ExportObjectKey: ExportRowSnapshot]) async throws -> [ExportDatabaseItem] {
        let databases = try await reader.fetchDatabases()
        let tablesByDatabase = await reader.fetchTablesGroupedByDatabase()
        var items: [ExportDatabaseItem] = []
        for dbName in databases {
            let isCurrentDB = CatalogName.same(dbName, connection.database)
            let tables = if let described = tablesByDatabase[CatalogName(dbName)] {
                described
            } else {
                await tables(in: dbName, isCurrentDatabase: isCurrentDB)
            }
            let loaded = await loadObjects(
                containerName: dbName,
                schema: isCurrentDB ? nil : dbName,
                tables: tables,
                includesPrincipals: isCurrentDB
            )
            let objectItems = loaded.map { object in
                restoring(
                    object,
                    priorRows: priorRows,
                    container: dbName,
                    containerRef: .database(dbName),
                    isCurrentContainer: isCurrentDB
                )
            }
            guard !objectItems.isEmpty else { continue }
            items.append(ExportDatabaseItem(
                name: dbName,
                objects: objectItems,
                isExpanded: isCurrentDB || preselectionNames(.database(dbName))
            ))
        }
        items.sort { item1, item2 in
            if CatalogName.same(item1.name, connection.database) { return true }
            if CatalogName.same(item2.name, connection.database) { return false }
            return item1.name < item2.name
        }
        return items
    }

    /// Reads the side kinds a collapsed schema left unread, for the dialog to merge into its row.
    func loadUnloadedObjects(of item: ExportDatabaseItem) async -> [ExportObjectItem] {
        let kinds = item.unloadedKinds.intersection(supportedObjectKinds)
        guard !kinds.isEmpty else { return [] }
        let defaultSchema = PluginManager.shared.defaultSchemaName(for: connection.type)
        let request = ExportObjectLoader.Request(
            containerName: item.name,
            schema: item.name,
            kinds: kinds,
            offersServerWideRoutines: item.name.caseInsensitiveCompare(defaultSchema) == .orderedSame
        )
        return await reader.loadObjects(request: request, tables: []).map { object in
            restoring(
                object,
                priorRows: [:],
                container: item.name,
                containerRef: .schema(database: exportDatabaseName, schema: item.name),
                isCurrentContainer: item.name.caseInsensitiveCompare(defaultSchema) == .orderedSame
            )
        }
    }

    // A filter must not make a preselection or a saved selection export less than it names.
    private func isShown(_ schema: String, defaultSchema: String) -> Bool {
        schemaFilter.isEmpty
            || schemaFilter.contains(CatalogName(schema))
            || pinnedSchemas.contains(CatalogName(schema))
            || schema.caseInsensitiveCompare(defaultSchema) == .orderedSame
            || preselectionNames(schema)
            || selectsWholeSchema(schema)
    }

    private func preselectionNames(_ schema: String) -> Bool {
        preselectionNames(.schema(database: exportDatabaseName, schema: schema))
    }

    private func preselectionNames(_ container: DatabaseContainerRef) -> Bool {
        preselection.containerNames.contains { CatalogName.same($0, container.name) }
            || preselection.tableScopes.contains(container)
    }

    /// Exporting a whole database or schema selects every kind in it, so none of it can wait for
    /// an expansion the user has no reason to make.
    private func selectsWholeSchema(_ schema: String) -> Bool {
        preselection.selectsAllObjects(in: .schema(database: exportDatabaseName, schema: schema))
    }

    /// One listing for every shown schema where the engine has one, else one read per schema.
    private func tables(inSchemas schemas: [String]) async throws -> [CatalogName: [TableInfo]] {
        guard !schemas.isEmpty else { return [:] }
        var grouped: [CatalogName: [TableInfo]] = [:]
        guard let listed = try await reader.fetchTables(inSchemas: schemas) else {
            for schema in schemas {
                grouped[CatalogName(schema)] = try await reader.fetchTables(schema: schema)
            }
            return grouped
        }
        let requested = Set(schemas.map { CatalogName($0) })
        for table in listed {
            guard let schema = table.schema.map({ CatalogName($0) }), requested.contains(schema) else { continue }
            grouped[schema, default: []].append(table)
        }
        return grouped
    }

    /// What the driver says a database holds, for a database the catalog read did not describe.
    ///
    /// A database the account can list but not open answers with the server's own refusal (MySQL
    /// reports `1044 Access denied` for one it lists in `SHOW DATABASES`), and one engine's export
    /// dialog must not close over another's privileges: the database becomes an empty group, the
    /// way a database with no objects already does, and the rest of the tree is built.
    private func tables(in database: String, isCurrentDatabase: Bool) async -> [TableInfo] {
        do {
            return try await reader.fetchTables(schema: isCurrentDatabase ? nil : database)
        } catch {
            Self.logger.warning(
                "Export tree read no tables for \(database, privacy: .private(mask: .hash)): \(error.publicLogShape, privacy: .public)"
            )
            return []
        }
    }

    private func buildFlatDatabaseItem(
        name: String,
        priorRows: [ExportObjectKey: ExportRowSnapshot]
    ) async throws -> ExportDatabaseItem? {
        let tables = try await reader.fetchTables(schema: nil)
        let loaded = await loadObjects(
            containerName: "", schema: nil, tables: tables, includesPrincipals: true)
        let objectItems = loaded.map { object in
            restoring(
                object,
                priorRows: priorRows,
                container: name,
                containerRef: .database(name),
                isCurrentContainer: true
            )
        }
        guard !objectItems.isEmpty else { return nil }
        return ExportDatabaseItem(
            name: name,
            title: DatabaseEndpoint.label(for: name, type: connection.type),
            objects: objectItems,
            isExpanded: true
        )
    }

    // Principals and schema-less routines are server-wide: under every container they would be written once per container.
    private func loadObjects(
        containerName: String,
        schema: String?,
        tables: [TableInfo],
        includesPrincipals: Bool,
        excluding excludedKinds: Set<PluginExportObjectKind> = []
    ) async -> [ExportObjectItem] {
        var kinds = supportedObjectKinds.subtracting(excludedKinds)
        if !includesPrincipals { kinds.remove(.grant) }
        guard !kinds.isEmpty else { return [] }
        let request = ExportObjectLoader.Request(
            containerName: containerName, schema: schema, kinds: kinds, offersServerWideRoutines: includesPrincipals)
        return await reader.loadObjects(request: request, tables: tables)
    }

    // Carries a row's checkboxes across a reload, falling back to what the preselection asked for.
    private func restoring(
        _ object: ExportObjectItem,
        priorRows: [ExportObjectKey: ExportRowSnapshot],
        container: String,
        containerRef: DatabaseContainerRef,
        isCurrentContainer: Bool
    ) -> ExportObjectItem {
        let priorRow = priorRows[ExportObjectKey(container: container, object: object)]
        return ExportObjectItem(
            name: object.name,
            databaseName: object.databaseName,
            kind: object.kind,
            identity: object.identity,
            parentTable: object.parentTable,
            routineKind: object.routineKind,
            isSelected: priorRow?.isSelected ?? preselection.selects(
                object: object.name,
                kind: object.kind,
                inContainer: containerRef,
                isCurrentContainer: isCurrentContainer
            ),
            optionValues: priorRow?.optionValues ?? [],
            rowScope: priorRow?.rowScope ?? .unrestricted
        )
    }
}
