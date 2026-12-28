//
//  PluginMetadataRegistryCuratedCapabilityTests.swift
//  TableProTests
//
//  A capability with no DriverPlugin static is curated per type. buildMetadataSnapshot has to
//  carry it over from the built-in entry, or loading the plugin resets it to the struct default
//  and the curated value never reaches the app (#2108).
//

import Foundation
@testable import TablePro
import TableProAutocomplete
import TableProPluginKit
import TableProUtilities
import Testing

private final class MockDuckDBPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock DuckDB"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the registry-distributed DuckDB plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "DuckDB"
    static let databaseDisplayName = "DuckDB"
    static let iconName = "duckdb-icon"
    static let defaultPort = 9_494

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockSQLitePlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock SQLite"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the bundled SQLite plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "SQLite"
    static let databaseDisplayName = "SQLite"
    static let iconName = "sqlite-icon"
    static let defaultPort = 0

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockMongoDBPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock MongoDB"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the registry-distributed MongoDB plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "MongoDB"
    static let databaseDisplayName = "MongoDB"
    static let iconName = "mongodb-icon"
    static let defaultPort = 27_017

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockSpannerPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock Spanner"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the registry-distributed Spanner plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "Spanner"
    static let databaseDisplayName = "Google Cloud Spanner"
    static let iconName = "spanner-icon"
    static let defaultPort = 0
    static let defaultSchemaName = "(default)"

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockMySQLPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock MySQL"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the bundled MySQL plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "MySQL"
    static let databaseDisplayName = "MySQL"
    static let iconName = "mysql-icon"
    static let defaultPort = 3_306

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockCassandraPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock Cassandra"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the registry-distributed Cassandra plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "Cassandra"
    static let databaseDisplayName = "Cassandra / ScyllaDB"
    static let iconName = "cassandra-icon"
    static let defaultPort = 9_042

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockDynamoDBPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock DynamoDB"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the registry-distributed DynamoDB plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "DynamoDB"
    static let databaseDisplayName = "Amazon DynamoDB"
    static let iconName = "dynamodb-icon"
    static let defaultPort = 0

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockHanaPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock SAP HANA"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the registry-distributed SAP HANA plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "SAP HANA"
    static let databaseDisplayName = "SAP HANA"
    static let iconName = "cylinder"
    static let defaultPort = 443

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockDamengPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock Dameng"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the registry-distributed Dameng plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "Dameng"
    static let databaseDisplayName = "Dameng DM8"
    static let iconName = "cylinder"
    static let defaultPort = 5_236

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockTrinoPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock Trino"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the registry-distributed Trino plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "Trino"
    static let databaseDisplayName = "Trino"
    static let iconName = "trino-icon"
    static let defaultPort = 8_080

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockPostgreSQLPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock PostgreSQL"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the bundled PostgreSQL plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "PostgreSQL"
    static let databaseDisplayName = "PostgreSQL"
    static let iconName = "postgresql-icon"
    static let defaultPort = 5_432

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockClickHousePlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock ClickHouse"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the bundled ClickHouse plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "ClickHouse"
    static let databaseDisplayName = "ClickHouse"
    static let iconName = "clickhouse-icon"
    static let defaultPort = 8_123

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockMSSQLPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock MSSQL"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Stands in for the registry-distributed SQL Server plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "SQL Server"
    static let databaseDisplayName = "SQL Server"
    static let iconName = "mssql-icon"
    static let defaultPort = 1_433

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class MockUnknownPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Mock Unknown"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "A plugin type the app has no curated entry for"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "NoCuratedEntryDB"
    static let databaseDisplayName = "No Curated Entry"
    static let iconName = "cylinder.fill"
    static let defaultPort = 1_234

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

@Suite("PluginMetadataRegistry curated capabilities", .serialized)
struct PluginMetadataRegistryCuratedCapabilityTests {
    @Test("etcd TLS Mode starts on Disabled, the mode the driver uses when none is chosen")
    func etcdTlsModeDefaultsToDisabled() throws {
        let snapshot = try #require(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: "etcd"))
        let field = try #require(snapshot.connection.additionalConnectionFields.first { $0.id == "etcdTlsMode" })
        #expect(field.defaultValue == "Disabled")
    }

    @Test("DuckDB stays unpoolable when its plugin registers")
    func duckDBKeepsItsPoolingOptOut() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockDuckDBPlugin.self)

        #expect(
            built.capabilities.supportsConnectionPooling == false,
            "A second duckdb_open is a different database, so metadata must stay on the session driver (#2108)"
        )
    }

    @Test("Curated DuckDB offers port forwards, no SSL section, and names the fields that hold its server")
    func duckDBCuratedTransportCapabilities() throws {
        let curated = try #require(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: "DuckDB"))

        #expect(curated.capabilities.supportsSSH, "Remote mode dials a TCP server a forward can carry")
        #expect(!curated.capabilities.supportsSSL, "Quack's TLS lives in the Remote fields, never the built-in section")
        #expect(
            curated.capabilities.serverEndpointFields
                == ServerEndpointFields(hostFieldId: "duckdbHost", portFieldId: "duckdbPort")
        )
        let declared = Set(curated.connection.additionalConnectionFields.map(\.id))
        #expect(declared.isSuperset(of: ["duckdbHost", "duckdbPort"]))
    }

    @Test("DuckDB keeps its server fields when its plugin registers")
    func duckDBKeepsItsServerEndpointFields() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockDuckDBPlugin.self)

        #expect(
            built.capabilities.serverEndpointFields
                == ServerEndpointFields(hostFieldId: "duckdbHost", portFieldId: "duckdbPort"),
            "No DriverPlugin declares them, so loading the plugin would otherwise forward the built-in Host"
        )
    }

    @Test("Only DuckDB keeps its server outside the built-in Host and Port")
    func onlyDuckDBNamesServerEndpointFields() {
        for entry in PluginMetadataRegistry.shared.builtInDefaults() where entry.typeId != "DuckDB" {
            #expect(entry.snapshot.capabilities.serverEndpointFields == nil, "\(entry.typeId)")
        }
    }

    @Test("DuckDB keeps its file signatures when its plugin registers")
    func duckDBKeepsItsFileSignatures() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockDuckDBPlugin.self)

        #expect(
            built.schema.fileSignatures == [.magic("DUCK", at: 8).andZeroes(at: 14, count: 6)],
            "No DriverPlugin declares a signature, so loading the plugin would otherwise erase it"
        )
    }

    @Test("SQLite keeps the file kinds a new database can be named with when its plugin registers")
    func sqliteKeepsItsNewDatabaseFileExtensions() throws {
        let curated = try #require(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: "SQLite"))

        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockSQLitePlugin.self)

        #expect(built.capabilities.newDatabaseFileExtensions == curated.schema.fileExtensions)
        #expect(built.capabilities.newDatabaseFileExtensions.first == "db")
    }

    @Test("Only a driver that creates a missing file offers a new one")
    func newDatabaseFilePerEngine() throws {
        let cases: [(typeId: String, createsMissingFile: Bool)] = [
            ("SQLite", true),
            ("libSQL", true),
            ("Turso", true),
            ("DuckDB", true),
            ("Beancount", false),
            ("MySQL", false),
            ("PostgreSQL", false),
        ]
        for entry in cases {
            let snapshot = try #require(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: entry.typeId))
            #expect(
                snapshot.capabilities.newDatabaseFileExtensions.isEmpty == !entry.createsMissingFile,
                "\(entry.typeId)"
            )
        }
    }

    @Test("MongoDB keeps its database-scoped authentication when its plugin registers")
    func mongoDBKeepsDatabaseScopedAuthentication() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockMongoDBPlugin.self)

        #expect(built.capabilities.authenticationIsDatabaseScoped == true)
    }

    @Test("MongoDB keeps its sampled columns and its structure matrix when its plugin registers")
    func mongoDBKeepsSampledColumnsAndStructureMatrix() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockMongoDBPlugin.self)

        #expect(
            built.capabilities.columnsAreSampled == true,
            "A structure sync would read a field missing from one sample as a field to remove"
        )
        #expect(StructureEditEligibility.allows(.renameColumn, on: .table, matrix: built.structureEditing.structureEdits))
        #expect(StructureEditEligibility.allows(.dropColumn, on: .table, matrix: built.structureEditing.structureEdits))
    }

    @Test("MongoDB keeps how its filters read fields when its plugin registers")
    func mongoDBKeepsHowItsFiltersReadFields() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockMongoDBPlugin.self)

        #expect(
            built.capabilities.patternFiltersReadAnyColumn == true,
            "Search all rows would drop number, date and boolean fields"
        )
        #expect(
            built.capabilities.filtersTypedByReadRows == true,
            "A pooled count would type a filter by nothing and disagree with the page"
        )
    }

    @Test("DynamoDB keeps its full-scan count when its plugin registers")
    func dynamoDBKeepsItsFullScanCount() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockDynamoDBPlugin.self)

        #expect(
            built.capabilities.exactRowCountIsFullScan == true,
            "Every automatic count would be a Scan of the whole table that AWS bills for"
        )
        #expect(built.capabilities.supportsRawFilter == false, "its driver refuses every raw filter")
    }

    @Test("Engines whose driver refuses or misreads a raw condition are not offered one", arguments: [
        "etcd", "DynamoDB", "Memcached", "Weaviate", "InfluxDB", "Kafka"
    ])
    func refusingEnginesOfferNoRawFilter(typeId: String) throws {
        let snapshot = try #require(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: typeId))

        #expect(snapshot.capabilities.supportsRawFilter == false)
    }

    @Test("Engines that run a raw condition natively still offer one", arguments: [
        "MySQL", "PostgreSQL", "SQL Server", "Oracle", "MongoDB", "Elasticsearch"
    ])
    func nativeEnginesOfferRawFilter(typeId: String) throws {
        let snapshot = try #require(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: typeId))

        #expect(snapshot.capabilities.supportsRawFilter)
    }

    // None of these has a `DriverPlugin` static, so a plugin that registers would reset them to the struct
    // defaults: counts on every open that read every partition, a header sort CQL refuses, and Match Any.
    @Test("Cassandra keeps its count, sort and filter limits when its plugin registers")
    func cassandraKeepsItsCuratedQueryLimits() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockCassandraPlugin.self)

        #expect(built.capabilities.exactRowCountIsFullScan == true)
        #expect(built.capabilities.supportsColumnSort == false)
        #expect(built.capabilities.supportsMatchAnyFilters == false)
        #expect(built.capabilities.pagination == .leadingRowsOnly(maximumRows: nil))
    }

    @Test("Redis, etcd and Kafka offer no column sort, since their commands take no ORDER BY", arguments: [
        "Redis", "etcd", "Kafka"
    ])
    func commandLanguagesWithoutOrderByOfferNoColumnSort(typeId: String) throws {
        let snapshot = try #require(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: typeId))

        #expect(snapshot.capabilities.supportsColumnSort == false)
    }

    @Test("ScyllaDB declares the same query limits as Cassandra on its own curated entry")
    func scyllaDBDeclaresTheCassandraQueryLimits() {
        let registry = PluginMetadataRegistry.shared
        let cassandra = registry.snapshot(forRegisteredTypeId: "Cassandra")?.capabilities
        let scylla = registry.snapshot(forRegisteredTypeId: "ScyllaDB")?.capabilities

        #expect(scylla?.exactRowCountIsFullScan == true)
        #expect(scylla?.supportsColumnSort == false)
        #expect(scylla?.supportsMatchAnyFilters == false)
        #expect(scylla?.pagination == .leadingRowsOnly(maximumRows: nil))
        #expect(scylla?.exactRowCountIsFullScan == cassandra?.exactRowCountIsFullScan)
        #expect(scylla?.supportsColumnSort == cassandra?.supportsColumnSort)
        #expect(scylla?.supportsMatchAnyFilters == cassandra?.supportsMatchAnyFilters)
    }

    // ScyllaDB's form shows its curated fields even once the Cassandra plugin is loaded (registerVariant).
    @Test("Cassandra and ScyllaDB offer the consistency levels their driver reads")
    func cassandraFamilyOffersConsistencyLevels() throws {
        let registry = PluginMetadataRegistry.shared
        let cassandra = try #require(registry.snapshot(forRegisteredTypeId: "Cassandra"))
            .connection.additionalConnectionFields
        let scylla = try #require(registry.snapshot(forRegisteredTypeId: "ScyllaDB"))
            .connection.additionalConnectionFields
        let expected = [
            "cassandraConsistency": ["", "LOCAL_ONE", "ONE", "TWO", "THREE", "QUORUM", "LOCAL_QUORUM", "EACH_QUORUM",
                                     "ALL", "ANY"],
            "cassandraSerialConsistency": ["", "SERIAL", "LOCAL_SERIAL"],
        ]

        for (id, values) in expected {
            for fields in [cassandra, scylla] {
                let field = try #require(fields.first { $0.id == id })
                guard case .dropdown(let options) = field.fieldType else {
                    Issue.record("\(id) is not a dropdown")
                    continue
                }
                let offered = options.map { $0.value }
                #expect(offered == values, "\(id)")
                #expect(field.section == .advanced)
            }
        }
    }

    // Measured: `ADD … NOT NULL` and `COMMENT ON COLUMN` are syntax errors, `ALTER … TYPE` is refused, and only a
    // primary key column can be renamed, so the Structure tab offers adding and dropping a column and nothing else.
    @Test("Cassandra and ScyllaDB offer only the column edits CQL can run", arguments: ["Cassandra", "ScyllaDB"])
    func cassandraStructureEdits(typeId: String) throws {
        let snapshot = try #require(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: typeId))
        let matrix = snapshot.structureEditing.structureEdits

        #expect(StructureEditEligibility.allows(.addColumn, on: .table, matrix: matrix))
        #expect(StructureEditEligibility.allows(.dropColumn, on: .table, matrix: matrix))
        for operation in [StructureEditOperation.renameColumn, .changeColumnType, .setNotNull, .commentOnColumn,
                          .addIndex, .dropIndex] {
            #expect(!StructureEditEligibility.allows(operation, on: .table, matrix: matrix), "\(operation)")
        }
        #expect(snapshot.schema.structureColumnFields == [.name, .type])
        #expect(snapshot.capabilities.supportsAddIndex == false)
        #expect(snapshot.capabilities.supportsRoutines)
        #expect(snapshot.capabilities.supportsDatabaseTriggerBrowse)
    }

    @Test("Cassandra and ScyllaDB list user-defined types before their plugin loads", arguments: ["Cassandra", "ScyllaDB"])
    func cassandraBrowsesUserDefinedTypes(typeId: String) throws {
        let snapshot = try #require(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: typeId))

        #expect(snapshot.capabilities.supportsUserDefinedTypeBrowse)
    }

    @Test("Cassandra keeps its structure edits when its plugin registers")
    func cassandraKeepsStructureEdits() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockCassandraPlugin.self)
        #expect(!StructureEditEligibility.allows(.renameColumn, on: .table, matrix: built.structureEditing.structureEdits))
    }

    @Test("MySQL keeps browsing only inside a selected database when its plugin registers")
    func mySQLKeepsBrowsingRequiresSelectedDatabase() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockMySQLPlugin.self)

        #expect(built.capabilities.browsingRequiresSelectedDatabase == true)
    }

    @Test("MySQL keeps its socket on this Mac when its plugin registers")
    func mySQLKeepsItsLocalSocket() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockMySQLPlugin.self)
        #expect(built.connection.defaultLocalSocketPath == MySQLLocalSocket.defaultPath)
    }

    // A MySQL-protocol session opened with no database has none at all, so it lists nothing until
    // one is chosen. Databend's session falls back to its `default` database instead.
    @Test("Only the MySQL engines with no default database require a selected database to browse")
    func browsingRequiresSelectedDatabasePerEngine() {
        let registry = PluginMetadataRegistry.shared

        for typeId in ["MySQL", "MariaDB", "TiDB", "OceanBase"] {
            #expect(
                registry.snapshot(forRegisteredTypeId: typeId)?.capabilities.browsingRequiresSelectedDatabase == true,
                "\(typeId)"
            )
        }
        for typeId in ["Databend", "PostgreSQL", "ClickHouse"] {
            #expect(
                (registry.snapshot(forRegisteredTypeId: typeId)?.capabilities.browsingRequiresSelectedDatabase ?? false)
                    == false,
                "\(typeId)"
            )
        }
    }

    // A seek trusts the key to name one row: Redshift, Snowflake and BigQuery accept duplicate keys.
    @Test("Only the engines that enforce their keys seek keyed pages")
    func seeksKeyedPagesPerEngine() {
        let registry = PluginMetadataRegistry.shared
        for typeId in ["MySQL", "MariaDB", "PostgreSQL", "SQLite"] {
            #expect(registry.snapshot(forRegisteredTypeId: typeId)?.capabilities.seeksKeyedPages == true, "\(typeId)")
        }
        for typeId in ["Redshift", "Snowflake", "BigQuery", "KingbaseES", "SQL Server", "DuckDB", "ClickHouse"] {
            #expect(
                (registry.snapshot(forRegisteredTypeId: typeId)?.capabilities.seeksKeyedPages ?? false) == false,
                "\(typeId)"
            )
        }
    }

    // The engines listed make one column read before a whole-table export, so no other engine pays for it.
    @Test("Only MySQL and MariaDB are asked whether `SELECT *` leaves a column out")
    func leavesColumnsOutOfStarPerEngine() {
        let registry = PluginMetadataRegistry.shared
        for typeId in ["MySQL", "MariaDB"] {
            #expect(registry.snapshot(forRegisteredTypeId: typeId)?.capabilities.leavesColumnsOutOfStar == true, "\(typeId)")
        }
        for typeId in ["TiDB", "PostgreSQL", "SQLite", "SQL Server", "Oracle"] {
            #expect(
                (registry.snapshot(forRegisteredTypeId: typeId)?.capabilities.leavesColumnsOutOfStar ?? false) == false,
                "\(typeId)"
            )
        }
    }

    @Test("Only the engines whose driver settles ties itself keep the key out of a sort")
    func sortsTiesByPrimaryKeyPerEngine() {
        let registry = PluginMetadataRegistry.shared
        for typeId in ["DynamoDB", "SurrealDB"] {
            #expect(registry.snapshot(forRegisteredTypeId: typeId)?.capabilities.sortsTiesByPrimaryKey == false, "\(typeId)")
        }
        for typeId in ["MySQL", "PostgreSQL", "SQLite", "SQL Server", "Oracle", "BigQuery", "ClickHouse"] {
            #expect(registry.snapshot(forRegisteredTypeId: typeId)?.capabilities.sortsTiesByPrimaryKey == true, "\(typeId)")
        }
    }

    @Test("MySQL, PostgreSQL and SQLite keep seeking keyed pages when their plugins register")
    func seeksKeyedPagesSurvivesRegistration() {
        let registry = PluginMetadataRegistry.shared
        #expect(registry.buildMetadataSnapshot(from: MockMySQLPlugin.self).capabilities.seeksKeyedPages)
        #expect(registry.buildMetadataSnapshot(from: MockPostgreSQLPlugin.self).capabilities.seeksKeyedPages)
        #expect(registry.buildMetadataSnapshot(from: MockSQLitePlugin.self).capabilities.seeksKeyedPages)
    }

    @Test("Spanner keeps its implicit schema when its plugin registers")
    func spannerKeepsItsImplicitSchema() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockSpannerPlugin.self)

        #expect(built.schema.implicitSchemaName == "(default)")
        #expect(built.schema.defaultSchemaName == "(default)")
    }

    // Only its driver knows whether the database speaks GoogleSQL or PostgreSQL, so a page can match a pattern and a
    // statement the host writes cannot.
    @Test("Spanner keeps its driver's regex filter when its plugin registers")
    func spannerKeepsItsRegexFilter() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockSpannerPlugin.self)

        #expect(built.capabilities.regexFilters == .driver)
        #expect(!built.hostWritesRegexFilters)
    }

    @Test("An engine with a named default schema declares no implicit schema")
    func duckDBHasNoImplicitSchema() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockDuckDBPlugin.self)

        #expect(built.schema.implicitSchemaName == nil)
    }

    @Test("SAP HANA keeps Verify Identity and forced TLS when its plugin registers")
    func hanaKeepsItsTLSDefaults() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockHanaPlugin.self)

        #expect(built.capabilities.defaultSSLMode == .verifyIdentity)
        #expect(built.capabilities.supportsOpportunisticTLS == false)
        #expect(built.capabilities.tlsImpliedPorts == [443])
        #expect(built.capabilities.verifiesServerWithSystemTrust == true)
    }

    @Test("SAP HANA keeps LOB and spatial columns out of a keyless row match when its plugin registers")
    @MainActor
    func hanaKeepsItsRowMatchExclusions() {
        let registry = PluginMetadataRegistry.shared

        let built = registry.buildMetadataSnapshot(from: MockHanaPlugin.self)
        let prefixes = built.schema.rowMatchExcludedTypePrefixes
        let columns = [
            "ID": "INTEGER", "NAME": "NVARCHAR(100)", "RAW": "VARBINARY(16)", "AT": "TIMESTAMP",
            "PHOTO": "BLOB", "NOTES": "CLOB", "BODY": "NCLOB", "SEARCHABLE": "TEXT", "BYTES": "BINTEXT",
            "SHAPE": "ST_GEOMETRY(4326)", "SPOT": "ST_POINT"
        ].map { name, type in
            ColumnInfo(name: name, dataType: type, isNullable: true, isPrimaryKey: false)
        }

        #expect(
            QueryExecutor.columns(in: columns, typedAnyOf: prefixes)
                == ["PHOTO", "NOTES", "BODY", "SEARCHABLE", "BYTES", "SHAPE", "SPOT"]
        )
    }

    @Test("Dameng keeps its LOB handling, identifier rules and principal limits when its plugin registers")
    @MainActor
    func damengKeepsItsCuratedFacts() throws {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockDamengPlugin.self)
        let columns = [
            "ID": "INT", "NAME": "VARCHAR(50)", "RAW": "VARBINARY(16)", "BODY": "CLOB", "NOTES": "TEXT",
            "LOG": "LONGVARCHAR", "PHOTO": "BLOB", "SCAN": "IMAGE", "DUMP": "LONGVARBINARY", "FILE": "BFILE"
        ].map { name, type in
            ColumnInfo(name: name, dataType: type, isNullable: true, isPrimaryKey: false)
        }

        #expect(
            QueryExecutor.columns(in: columns, typedAnyOf: built.schema.rowMatchExcludedTypePrefixes)
                == ["BODY", "NOTES", "LOG", "PHOTO", "SCAN", "DUMP", "FILE"]
        )
        #expect(built.capabilities.largeValueFunctions == .dameng)
        #expect(built.capabilities.supportsPrincipalConnectionLimit == false)
        #expect(built.capabilities.supportsRoleLogin == false)
        let rules = try #require(built.schema.identifierRules)
        #expect(rules.folding == .upper)
        #expect(rules.reservedWords.isSuperset(of: ["TOP", "ROWNUM", "LIST", "VERIFY", "CLUSTER"]))
        #expect(!rules.reservedWords.contains("SYSDATE"))
        #expect(built.capabilities.defaultSSLMode == .preferred)
        #expect(built.capabilities.supportsOpportunisticTLS)
        #expect(built.capabilities.verifiesServerWithSystemTrust)
    }

    @Test("The curated SAP HANA entry declares what its plugin declares")
    func hanaCuratedEntryMatchesThePlugin() throws {
        let curated = try #require(
            PluginMetadataRegistry.shared.builtInDefaults().first { $0.typeId == "SAP HANA" }?.snapshot
        )
        let dialect = try #require(curated.editor.sqlDialect)
        let plan = try #require(curated.explainVariants.first)

        #expect(curated.defaultPort == 443)
        #expect(curated.supportsForeignKeys == true)
        #expect(curated.explainVariants.count == 1)
        #expect(plan.sqlPrefix == "EXPLAIN PLAN FOR")
        #expect(plan.format == .indentedText)
        #expect(dialect.regexSyntax == .unsupported)
        #expect(dialect.autoLimitStyle == .limit)
        #expect(dialect.caseSensitivityStyle == .caseFoldFunction)
        #expect(dialect.lexicalFeatures == SQLLexicalFeatures.dollarAndHashInIdentifiers)
        #expect(curated.capabilities.defaultSSLMode == .verifyIdentity)
        #expect(curated.capabilities.supportsOpportunisticTLS == false)
    }

    @Test("Trino keeps its TLS port, system trust and no plaintext fallback when its plugin registers")
    func trinoKeepsItsTLSCapabilities() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockTrinoPlugin.self)

        #expect(built.capabilities.tlsImpliedPorts == [443])
        #expect(built.capabilities.verifiesServerWithSystemTrust == true)
        #expect(built.capabilities.supportsOpportunisticTLS == false)
    }

    @Test("ClickHouse keeps its TLS ports and system trust when its plugin registers")
    func clickHouseKeepsItsTLSCapabilities() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockClickHousePlugin.self)

        #expect(built.capabilities.tlsImpliedPorts == [8_443, 443])
        #expect(built.capabilities.verifiesServerWithSystemTrust == true)
    }

    @Test("PostgreSQL keeps system trust, and TLS asked for without a mode stays Required, when its plugin registers")
    func postgreSQLKeepsItsTLSCapabilities() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockPostgreSQLPlugin.self)

        #expect(built.capabilities.verifiesServerWithSystemTrust == true)
        #expect(built.capabilities.requestedTLSVerifiesIdentity == false)
    }

    @Test("Trino and ClickHouse keep Verify Identity for TLS asked for without a mode when their plugins register")
    func requestedTLSSurvivesRegistration() {
        let registry = PluginMetadataRegistry.shared

        #expect(registry.buildMetadataSnapshot(from: MockTrinoPlugin.self).capabilities.requestedTLSVerifiesIdentity)
        #expect(registry.buildMetadataSnapshot(from: MockClickHousePlugin.self).capabilities.requestedTLSVerifiesIdentity)
        #expect(registry.buildMetadataSnapshot(from: MockHanaPlugin.self).capabilities.requestedTLSVerifiesIdentity)
    }

    @Test(
        "The libpq engines check the system trust store, while TLS asked for without a mode stays Required",
        arguments: ["PostgreSQL", "Redshift", "CockroachDB", "KingbaseES"]
    )
    func libpqEnginesSplitTheTwoTLSFlags(typeId: String) throws {
        let curated = try #require(
            PluginMetadataRegistry.shared.builtInDefaults().first { $0.typeId == typeId }?.snapshot
        )

        #expect(curated.capabilities.verifiesServerWithSystemTrust == true)
        #expect(curated.capabilities.requestedTLSVerifiesIdentity == false)
    }

    @Test(
        "The engines that already verified the system trust store keep both TLS flags",
        arguments: ["SAP HANA", "Kafka", "Trino", "Presto", "Qdrant", "DuckDB", "ClickHouse"]
    )
    func systemTrustEnginesKeepBothTLSFlags(typeId: String) throws {
        let curated = try #require(
            PluginMetadataRegistry.shared.builtInDefaults().first { $0.typeId == typeId }?.snapshot
        )

        #expect(curated.capabilities.verifiesServerWithSystemTrust == true)
        #expect(curated.capabilities.requestedTLSVerifiesIdentity == true)
    }

    @Test("etcd offers no generic SSL Mode, since its driver reads only its own TLS Mode field")
    @MainActor
    func etcdDeclaresNoGenericSSL() {
        #expect(PluginManager.shared.supportsSSL(for: .etcd) == false)
        #expect(PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: "etcd")?.capabilities.supportsSSL == false)
    }

    @Test("SQL Server keeps its system trust and its missing client certificate fields when its plugin registers")
    func mssqlKeepsItsClientCertificateOptOut() {
        let built = PluginMetadataRegistry.shared.buildMetadataSnapshot(from: MockMSSQLPlugin.self)

        #expect(built.capabilities.verifiesServerWithSystemTrust == true)
        #expect(built.capabilities.supportsClientCertificates == false)
    }

    @Test("A plugin with no curated entry falls back to the defaults")
    func unknownPluginUsesTheStructDefaults() {
        let registry = PluginMetadataRegistry.shared
        #expect(registry.snapshot(forRegisteredTypeId: MockUnknownPlugin.databaseTypeId) == nil)

        let built = registry.buildMetadataSnapshot(from: MockUnknownPlugin.self)

        #expect(built.capabilities.supportsConnectionPooling == true)
        #expect(built.capabilities.authenticationIsDatabaseScoped == false)
        #expect(built.capabilities.browsingRequiresSelectedDatabase == false)
        #expect(built.capabilities.exactRowCountIsFullScan == false)
        #expect(built.capabilities.seeksKeyedPages == false)
        #expect(built.capabilities.supportsColumnSort == true)
        #expect(built.capabilities.supportsMatchAnyFilters == true)
        #expect(built.capabilities.supportsRawFilter == true)
        #expect(built.capabilities.columnsAreSampled == false)
        #expect(built.capabilities.patternFiltersReadAnyColumn == false)
        #expect(built.capabilities.filtersTypedByReadRows == false)
        #expect(built.capabilities.tlsImpliedPorts.isEmpty)
        #expect(built.capabilities.verifiesServerWithSystemTrust == false)
        #expect(built.capabilities.requestedTLSVerifiesIdentity == false)
        #expect(built.capabilities.supportsClientCertificates == true)
        #expect(built.capabilities.newDatabaseFileExtensions.isEmpty)
        #expect(built.schema.implicitSchemaName == nil)
    }
}
