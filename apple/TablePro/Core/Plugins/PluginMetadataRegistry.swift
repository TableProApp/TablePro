import Foundation
import os
import TableProAutocomplete
import TableProPluginKit
import TableProUtilities

struct PluginMetadataSnapshot: Sendable {
    let displayName: String
    let iconName: String
    let defaultPort: Int
    let requiresAuthentication: Bool
    let supportsForeignKeys: Bool
    let supportsSchemaEditing: Bool
    let isDownloadable: Bool
    let primaryUrlScheme: String
    let parameterStyle: ParameterStyle
    let navigationModel: NavigationModel
    let explainVariants: [ExplainVariant]
    let pathFieldRole: PathFieldRole
    let supportsHealthMonitor: Bool
    let urlSchemes: [String]
    let postConnectActions: [PostConnectAction]
    let brandColorHex: String
    let queryLanguageName: String
    let editorLanguage: EditorLanguage
    let connectionMode: ConnectionMode
    let supportsDatabaseSwitching: Bool
    var structureEditing = SchemaEditingSupport()

    let capabilities: CapabilityFlags
    let schema: SchemaInfo
    var editor: EditorConfig
    let connection: ConnectionConfig

    struct CapabilityFlags: Sendable {
        let supportsSchemaSwitching: Bool
        var schemaSwitchScopesUnqualifiedNames: Bool = false
        // False where the database is named per request or per session object, so no statement the driver sends moves it.
        var statementsCanSwitchDatabase: Bool = true
        let supportsImport: Bool
        let supportsExport: Bool
        let supportsSSH: Bool
        let supportsSSL: Bool
        let supportsCascadeDrop: Bool
        let supportsForeignKeyDisable: Bool
        let supportsReadOnlyMode: Bool
        let supportsQueryProgress: Bool
        let requiresReconnectForDatabaseSwitch: Bool
        let supportsDropDatabase: Bool
        var supportsRenameTable: Bool = false
        var supportsRenameView: Bool = false
        var supportsRenameDatabase: Bool = false
        var supportsRenameSchema: Bool = false
        var supportsDocumentEditing: Bool = false
        var supportsFieldRemoval: Bool = false
        // `var` with defaults so existing call sites compile without passing these fields
        var supportsDropSchema: Bool = false
        var supportsCreateSchema: Bool = false
        var supportsSchemaOwner: Bool = false
        var supportsSchemaPrivileges: Bool = false
        var supportsAddColumn: Bool = true
        var supportsModifyColumn: Bool = true
        var supportsDropColumn: Bool = true
        var supportsRenameColumn: Bool = false
        var supportsAddIndex: Bool = true
        var supportsDropIndex: Bool = true
        var supportsModifyPrimaryKey: Bool = true
        var supportsTriggers: Bool = false
        var supportsTriggerEditing: Bool = false
        var supportsCheckConstraints: Bool = false
        var supportsCheckConstraintEditing: Bool = false
        var supportsGeneratedColumns: Bool = false
        var supportsRoutines: Bool = false
        var supportsDatabaseTriggerBrowse: Bool = false
        var supportsUserDefinedTypeBrowse: Bool = false
        var defaultSSLMode: SSLMode = .disabled
        var supportsOpportunisticTLS: Bool = true
        var tlsImpliedPorts: [Int] = []
        // Verify Identity with no CA file checks the server against the system trust store.
        var verifiesServerWithSystemTrust: Bool = false
        // A URL or port that asks for TLS without naming a mode gets Verify Identity rather than Required. Kept apart from
        // `verifiesServerWithSystemTrust`: a libpq server on a private CA that connects with `ssl=true` today would stop.
        var requestedTLSVerifiesIdentity: Bool = false
        // Whether the form offers a client certificate and key. SQL Server's FreeTDS and Teradata's
        // driver send neither.
        var supportsClientCertificates: Bool = true
        var supportsClientKeyPassphrase: Bool = false
        var supportsConnectionPooling: Bool = true
        // Whether two pooled drivers for the same connection sit on one physical session. Snowflake
        // keys its session on the account and role and deliberately not on the database, so every
        // pooled scope shares one mutable `currentDatabase`: a statement that selects a database on
        // behalf of one entry selects it for all of them.
        var pooledDriversShareOneSession: Bool = false
        var authenticationIsDatabaseScoped: Bool = false
        // Whether a connection that names no database has nothing to browse until one is chosen. A
        // MySQL session opened without one has no current database: `SHOW TABLES` there is
        // `ERROR 1046 No database selected`. An engine whose session falls back to a default
        // database, such as ClickHouse's `default`, leaves this false.
        var browsingRequiresSelectedDatabase: Bool = false
        var pagination: PaginationCapability = .offset
        // Whether a table page in key order is read past the edge row of the page beside it rather than at its offset.
        // A seek trusts the key to name one row, so only an engine that enforces a primary key as unique seeks:
        // Redshift, Snowflake and BigQuery accept duplicate keys, and a seek past one would skip its twins.
        var seeksKeyedPages: Bool = false
        // Whether an exact count reads the whole table with no estimate to stand in for it, and only the driver
        // knows how to count it. DynamoDB bills a `Scan` of every item and has no `COUNT(*)`; Cassandra reads
        // every partition, because `LIMIT` does not bound `COUNT(*)`, and a filtered count needs CQL the host
        // cannot write. Such an engine is counted only when the user asks, and only by its driver.
        var exactRowCountIsFullScan: Bool = false
        // Whether a table can be ordered by any of its columns. CQL orders rows only by clustering columns inside
        // one partition, so a Cassandra table offers no column sort and a query result sorts the rows it holds.
        var supportsColumnSort: Bool = true
        // Whether a sorted page of an engine with a SQL dialect takes the primary key after the sorted columns. False
        // where the driver breaks ties itself, as SurrealDB's does, or where a second column costs the engine's own
        // order: DynamoDB runs an ORDER BY of its sort key alone, and the driver keeps ties in the order it read them.
        var sortsTiesByPrimaryKey: Bool = true
        // Whether filters can ask for rows matching any one of several conditions. CQL has no `OR`.
        var supportsMatchAnyFilters: Bool = true
        // Who writes a regex filter. An engine whose dialect has none is offered no regex operator unless its driver
        // writes one of its own.
        var regexFilters: RegexFilterSyntax = .dialect
        // Whether a filter row can hold a condition written in the engine's own query language. A
        // driver that answers one with an error, such as etcd or DynamoDB, or reads it as a column
        // name, is not offered the row at all.
        var supportsRawFilter: Bool = true
        // Whether a table's columns are a sample of its rows rather than a declared schema. A
        // MongoDB collection lists the fields found in its first documents, so a field missing from
        // one side's list says nothing about whether that side holds it.
        var columnsAreSampled: Bool = false
        // Whether a contains, starts with or ends with filter matches a scalar column of any type by the text it shows,
        // so a search can send number and date columns too. MongoDB's builder converts the value before it matches.
        var patternFiltersReadAnyColumn: Bool = false
        // Whether the driver types a filter's values by the kinds it learned from rows it read, so a count of a
        // filtered table runs on the driver that read the page. A pooled driver read nothing and would type the same
        // filter another way: a date compared as a string counts no rows.
        var filtersTypedByReadRows: Bool = false
        var isEngineReadOnly: Bool = false

        // Which connection field carries the path of the local database file this driver opens,
        // for the types that open one. Nil for every driver that reaches its database over the
        // network, which is what makes it the test for "can this connection name a remote file".
        var localFilePathField: LocalFilePathField?

        // The plugin fields that name the server, for a type the built-in Host and Port do not
        // reach. Nil for every type whose driver dials `config.host`, which is what keeps a tunnel
        // forwarding and rewriting the built-in endpoint there.
        var serverEndpointFields: ServerEndpointFields?

        // Fields an older driver ignores to the user's cost, so a connection that sets one is refused when the driver
        // lacks the field or the chosen dropdown option (DriverSettingNotSupportedError).
        var fieldsRequiringDriverSupport: [String] = []

        // The extensions a new database file can be named with, the first one preferred. Empty
        // when the driver refuses a path with nothing at it, as Beancount does, so the form offers
        // no way to name one. DuckDB lists only its own format: a missing Parquet or CSV path is
        // refused rather than created.
        var newDatabaseFileExtensions: [String] = []

        var supportsSOCKSProxy: Bool { supportsSSH }

        // `cloudflared access tcp` forwards a loopback port just as an SSH tunnel does. A stored flag
        // drifted: it defaulted to true in the built-in snapshots, so a registry type the plugin
        // declares without SSH offered Cloudflare Tunnel until that plugin was installed.
        var supportsCloudflareTunnel: Bool { supportsSSH }

        // A tunnel command forwards a loopback port to the server the connection names, so it
        // applies wherever an SSH tunnel would. Computed for the same reason `supportsSOCKSProxy`
        // is: a stored flag would need an opt-out line in every hand-written snapshot.
        var supportsTunnelCommand: Bool { supportsSSH }

        // Whether this type may point at a file on an SSH server instead of a local one.
        // Deliberately not derived from `localFilePathField`. Beancount opens a local file and must
        // still be excluded: a ledger is a graph of files reached through `include`, so one file
        // out of it either fails to load or presents incomplete accounts, which is worse.
        var supportsRemoteDatabaseFile: Bool = false

        // Whether this type can run its statements on an SSH server against a live database file,
        // rather than only fetching a read-only copy. True for SQLite alone today, because the
        // remote agent opens the file with the server's `libsqlite3`.
        var supportsRemoteDatabaseSession: Bool = false

        // Whether the file can be encrypted, with the connection's password as its key. The form shows a row for it,
        // and a connect the driver refuses for the key asks for one.
        var takesFileEncryptionKey: Bool = false

        var supportsPrincipalConnectionLimit: Bool = true

        // False where the server makes the secret itself, so there is no password to type for a new principal.
        var supportsPrincipalPassword: Bool = true

        // False where users and roles are different kinds: there a role never logs in, and Can log in is a user's lock.
        var supportsRoleLogin: Bool = true

        // Set, a table page reads a large value's size and the start of its text through them, and loads the value on demand.
        var largeValueFunctions: LargeValueFunctions?

        // Whether `SELECT *` can leave out a column the table has, as MySQL's does an INVISIBLE one, so a read of every
        // column looks for one and names the columns when it finds it.
        var leavesColumnsOutOfStar: Bool = false

        // Whether a table's DDL can state a CHECK value list in the form `QuerySqlParser` reads. False where the
        // server rewrites the clause into another shape, or where the driver fills `allowedValues` itself.
        var readsCheckListsFromDDL: Bool = true

        // Whether the host may be `HOST\NAME`, whose port the driver looks up with SQL Server Browser.
        var hostNamesInstance: Bool = false

        var readOnlyEnforcement: ReadOnlyEnforcement = .loginPrivileges

        // The driver is what refuses a destructive or server-code effect for an external caller, because the host
        // cannot read its language in full. A loaded driver without `.statementPolicy` runs no external write.
        var statementPolicyInDriver: Bool = false

        // What the assistant's Edit mode runs besides reads on an engine with a query language of its own: the commands
        // that change data, from the engine's command reference, named as `QueryClassifier.dataCommands(of:)` names
        // them. Edit refuses every other command. Nil on an engine whose language is SQL, which the SQL reading decides,
        // and on an engine nobody curated, where Edit runs reads only.
        var dataCommands: Set<String>?

        static let defaults = CapabilityFlags(
            supportsSchemaSwitching: false,
            supportsImport: true,
            supportsExport: true,
            supportsSSH: true,
            supportsSSL: true,
            supportsCascadeDrop: false,
            supportsForeignKeyDisable: true,
            supportsReadOnlyMode: true,
            supportsQueryProgress: false,
            requiresReconnectForDatabaseSwitch: false,
            supportsDropDatabase: false,
            supportsAddColumn: true,
            supportsModifyColumn: true,
            supportsDropColumn: true,
            supportsRenameColumn: false,
            supportsAddIndex: true,
            supportsDropIndex: true,
            supportsModifyPrimaryKey: true,
            defaultSSLMode: .disabled,
            supportsOpportunisticTLS: true
        )
    }

    struct SchemaInfo: Sendable {
        let defaultSchemaName: String
        let defaultGroupName: String
        let tableEntityName: String
        let containerEntityName: String
        let schemaEntityName: String
        let defaultPrimaryKeyColumn: String?
        let immutableColumns: [String]
        let systemDatabaseNames: [String]
        let systemSchemaNames: [String]
        let fileExtensions: [String]
        // Curated in the app rather than declared by the plugin: claiming a format from the
        // system also needs a `CFBundleDocumentTypes` entry only the app bundle can make.
        let fileSignatures: [DatabaseFileSignature]
        let databaseGroupingStrategy: GroupingStrategy
        let structureColumnFields: [StructureColumnField]
        let implicitSchemaName: String?
        let rowMatchExcludedTypePrefixes: [String]
        // Column types whose keyless row match has to compare the server's own text rendering
        // rather than the value itself. A grid reads every cell back as text, and on these types
        // that text does not compare equal to what it was read from: measured on MySQL 8.4.11 and
        // OceanBase 4.4.2.1, a `FLOAT` holding 1.1 reads back `1.1` and `WHERE f = '1.1'` matches
        // no row, because the server widens the stored single to a different double than it parses
        // the literal into. `JSON` never compares equal to a string at all. Listing a type here
        // wraps only the keyless comparison, and only for the types measured to need it: `CONCAT`
        // over a `BIT` column returns its raw bytes and breaks a match that works today.
        let rowMatchTextTypePrefixes: [String]
        // The driver reads text it cannot convert with U+FFFD, the same text a stored U+FFFD reads as, so text holding
        // U+FFFD names no row and is never written back as read. SQL Server, through FreeTDS's replacement character.
        let readsUnreadableTextAsReplacement: Bool
        // Column types whose every value holds a type of its own, which the text a grid reads leaves out, so a value
        // written back from its text can come back as another type. SQL Server's sql_variant.
        let typedValueTypePrefixes: [String]
        // Teradata and Snowflake compare database names without regard to case, so `dbc` is the
        // system database `DBC`. Every other engine keeps case: MySQL can hold a user database `MySQL`.
        let systemDatabaseNamesIgnoreCase: Bool
        // Nil for an engine that keeps the case of an unquoted name, or whose rule is not curated yet.
        let identifierRules: SQLIdentifierRules?

        init(
            defaultSchemaName: String,
            defaultGroupName: String,
            tableEntityName: String,
            containerEntityName: String,
            schemaEntityName: String = "Schema",
            defaultPrimaryKeyColumn: String?,
            immutableColumns: [String],
            systemDatabaseNames: [String],
            systemSchemaNames: [String],
            fileExtensions: [String],
            fileSignatures: [DatabaseFileSignature] = [],
            databaseGroupingStrategy: GroupingStrategy,
            structureColumnFields: [StructureColumnField],
            implicitSchemaName: String? = nil,
            rowMatchExcludedTypePrefixes: [String] = [],
            rowMatchTextTypePrefixes: [String] = [],
            readsUnreadableTextAsReplacement: Bool = false,
            typedValueTypePrefixes: [String] = [],
            systemDatabaseNamesIgnoreCase: Bool = false,
            identifierRules: SQLIdentifierRules? = nil
        ) {
            self.defaultSchemaName = defaultSchemaName
            self.defaultGroupName = defaultGroupName
            self.tableEntityName = tableEntityName
            self.containerEntityName = containerEntityName
            self.schemaEntityName = schemaEntityName
            self.defaultPrimaryKeyColumn = defaultPrimaryKeyColumn
            self.immutableColumns = immutableColumns
            self.systemDatabaseNames = systemDatabaseNames
            self.systemSchemaNames = systemSchemaNames
            self.fileExtensions = fileExtensions
            self.fileSignatures = fileSignatures
            self.databaseGroupingStrategy = databaseGroupingStrategy
            self.structureColumnFields = structureColumnFields
            self.implicitSchemaName = implicitSchemaName
            self.rowMatchExcludedTypePrefixes = rowMatchExcludedTypePrefixes
            self.rowMatchTextTypePrefixes = rowMatchTextTypePrefixes
            self.readsUnreadableTextAsReplacement = readsUnreadableTextAsReplacement
            self.typedValueTypePrefixes = typedValueTypePrefixes
            self.systemDatabaseNamesIgnoreCase = systemDatabaseNamesIgnoreCase
            self.identifierRules = identifierRules
        }

        static let defaults = SchemaInfo(
            defaultSchemaName: "public",
            defaultGroupName: "main",
            tableEntityName: "Tables",
            containerEntityName: "Database",
            defaultPrimaryKeyColumn: nil,
            immutableColumns: [],
            systemDatabaseNames: [],
            systemSchemaNames: [],
            fileExtensions: [],
            databaseGroupingStrategy: .byDatabase,
            structureColumnFields: [.name, .type, .nullable, .defaultValue, .autoIncrement, .comment]
        )
    }

    struct EditorConfig: Sendable {
        var sqlDialect: SQLDialectDescriptor?
        let statementCompletions: [CompletionEntry]
        let columnTypesByCategory: [String: [String]]

        static let defaults = EditorConfig(
            sqlDialect: nil,
            statementCompletions: [],
            columnTypesByCategory: [
                "Integer": ["INTEGER", "INT", "SMALLINT", "BIGINT", "TINYINT"],
                "Float": ["FLOAT", "DOUBLE", "DECIMAL", "NUMERIC", "REAL"],
                "String": ["VARCHAR", "CHAR", "TEXT", "NVARCHAR", "NCHAR"],
                "Date": ["DATE", "TIME", "DATETIME", "TIMESTAMP"],
                "Binary": ["BLOB", "BINARY", "VARBINARY"],
                "Boolean": ["BOOLEAN", "BOOL"],
                "JSON": ["JSON"]
            ]
        )
    }

    struct ConnectionConfig: Sendable {
        let additionalConnectionFields: [ConnectionField]
        let category: DatabaseCategory
        let tagline: String
        let hidesBuiltInPassword: Bool
        // The driver takes no container name on the connection, so the built-in field would
        // be a second, meaningless place to type one: an embedded engine reads it from the
        // file it opens, Redis numbers its databases through its own field, and a key-value
        // store may have no container at all.
        let hidesBuiltInDatabase: Bool
        let defaultUnixSocketPath: String?
        // Non-nil means the form offers Connect Using > Socket.
        let defaultLocalSocketPath: String?
        let defaultHost: String?

        init(
            additionalConnectionFields: [ConnectionField] = [],
            category: DatabaseCategory = .other,
            tagline: String = "",
            hidesBuiltInPassword: Bool = false,
            hidesBuiltInDatabase: Bool = false,
            defaultUnixSocketPath: String? = nil,
            defaultLocalSocketPath: String? = nil,
            defaultHost: String? = nil
        ) {
            self.additionalConnectionFields = additionalConnectionFields
            self.category = category
            self.tagline = tagline
            self.hidesBuiltInPassword = hidesBuiltInPassword
            self.hidesBuiltInDatabase = hidesBuiltInDatabase
            self.defaultUnixSocketPath = defaultUnixSocketPath
            self.defaultLocalSocketPath = defaultLocalSocketPath
            self.defaultHost = defaultHost
        }

        static let defaults = ConnectionConfig()
    }

    func withIconName(_ newIconName: String) -> PluginMetadataSnapshot {
        PluginMetadataSnapshot(
            displayName: displayName, iconName: newIconName, defaultPort: defaultPort,
            requiresAuthentication: requiresAuthentication, supportsForeignKeys: supportsForeignKeys,
            supportsSchemaEditing: supportsSchemaEditing, isDownloadable: isDownloadable,
            primaryUrlScheme: primaryUrlScheme, parameterStyle: parameterStyle,
            navigationModel: navigationModel, explainVariants: explainVariants,
            pathFieldRole: pathFieldRole, supportsHealthMonitor: supportsHealthMonitor,
            urlSchemes: urlSchemes, postConnectActions: postConnectActions,
            brandColorHex: brandColorHex, queryLanguageName: queryLanguageName,
            editorLanguage: editorLanguage, connectionMode: connectionMode,
            supportsDatabaseSwitching: supportsDatabaseSwitching,
            structureEditing: structureEditing,
            capabilities: capabilities, schema: schema, editor: editor, connection: connection
        )
    }

    func withExplainVariants(_ newExplainVariants: [ExplainVariant]) -> PluginMetadataSnapshot {
        PluginMetadataSnapshot(
            displayName: displayName, iconName: iconName, defaultPort: defaultPort,
            requiresAuthentication: requiresAuthentication, supportsForeignKeys: supportsForeignKeys,
            supportsSchemaEditing: supportsSchemaEditing, isDownloadable: isDownloadable,
            primaryUrlScheme: primaryUrlScheme, parameterStyle: parameterStyle,
            navigationModel: navigationModel, explainVariants: newExplainVariants,
            pathFieldRole: pathFieldRole, supportsHealthMonitor: supportsHealthMonitor,
            urlSchemes: urlSchemes, postConnectActions: postConnectActions,
            brandColorHex: brandColorHex, queryLanguageName: queryLanguageName,
            editorLanguage: editorLanguage, connectionMode: connectionMode,
            supportsDatabaseSwitching: supportsDatabaseSwitching,
            structureEditing: structureEditing,
            capabilities: capabilities, schema: schema, editor: editor, connection: connection
        )
    }

    func withSystemNames(databases: [String], schemas: [String]) -> PluginMetadataSnapshot {
        PluginMetadataSnapshot(
            displayName: displayName, iconName: iconName, defaultPort: defaultPort,
            requiresAuthentication: requiresAuthentication, supportsForeignKeys: supportsForeignKeys,
            supportsSchemaEditing: supportsSchemaEditing, isDownloadable: isDownloadable,
            primaryUrlScheme: primaryUrlScheme, parameterStyle: parameterStyle,
            navigationModel: navigationModel, explainVariants: explainVariants,
            pathFieldRole: pathFieldRole, supportsHealthMonitor: supportsHealthMonitor,
            urlSchemes: urlSchemes, postConnectActions: postConnectActions,
            brandColorHex: brandColorHex, queryLanguageName: queryLanguageName,
            editorLanguage: editorLanguage, connectionMode: connectionMode,
            supportsDatabaseSwitching: supportsDatabaseSwitching,
            structureEditing: structureEditing,
            capabilities: capabilities,
            schema: SchemaInfo(
                defaultSchemaName: schema.defaultSchemaName,
                defaultGroupName: schema.defaultGroupName,
                tableEntityName: schema.tableEntityName,
                containerEntityName: schema.containerEntityName,
                schemaEntityName: schema.schemaEntityName,
                defaultPrimaryKeyColumn: schema.defaultPrimaryKeyColumn,
                immutableColumns: schema.immutableColumns,
                systemDatabaseNames: databases,
                systemSchemaNames: schemas,
                fileExtensions: schema.fileExtensions,
                fileSignatures: schema.fileSignatures,
                databaseGroupingStrategy: schema.databaseGroupingStrategy,
                structureColumnFields: schema.structureColumnFields,
                implicitSchemaName: schema.implicitSchemaName,
                rowMatchExcludedTypePrefixes: schema.rowMatchExcludedTypePrefixes,
                rowMatchTextTypePrefixes: schema.rowMatchTextTypePrefixes,
                readsUnreadableTextAsReplacement: schema.readsUnreadableTextAsReplacement,
                typedValueTypePrefixes: schema.typedValueTypePrefixes,
                systemDatabaseNamesIgnoreCase: schema.systemDatabaseNamesIgnoreCase,
                identifierRules: schema.identifierRules
            ),
            editor: editor,
            connection: connection
        )
    }

    func withBranding(from source: PluginMetadataSnapshot) -> PluginMetadataSnapshot {
        PluginMetadataSnapshot(
            displayName: source.displayName, iconName: source.iconName, defaultPort: defaultPort,
            requiresAuthentication: requiresAuthentication, supportsForeignKeys: supportsForeignKeys,
            supportsSchemaEditing: supportsSchemaEditing, isDownloadable: isDownloadable,
            primaryUrlScheme: primaryUrlScheme, parameterStyle: parameterStyle,
            navigationModel: navigationModel, explainVariants: explainVariants,
            pathFieldRole: pathFieldRole, supportsHealthMonitor: supportsHealthMonitor,
            urlSchemes: urlSchemes, postConnectActions: postConnectActions,
            brandColorHex: source.brandColorHex, queryLanguageName: queryLanguageName,
            editorLanguage: editorLanguage, connectionMode: connectionMode,
            supportsDatabaseSwitching: supportsDatabaseSwitching,
            structureEditing: structureEditing,
            capabilities: capabilities, schema: schema, editor: editor, connection: connection
        )
    }

    func withIsDownloadable(_ newIsDownloadable: Bool) -> PluginMetadataSnapshot {
        PluginMetadataSnapshot(
            displayName: displayName, iconName: iconName, defaultPort: defaultPort,
            requiresAuthentication: requiresAuthentication, supportsForeignKeys: supportsForeignKeys,
            supportsSchemaEditing: supportsSchemaEditing, isDownloadable: newIsDownloadable,
            primaryUrlScheme: primaryUrlScheme, parameterStyle: parameterStyle,
            navigationModel: navigationModel, explainVariants: explainVariants,
            pathFieldRole: pathFieldRole, supportsHealthMonitor: supportsHealthMonitor,
            urlSchemes: urlSchemes, postConnectActions: postConnectActions,
            brandColorHex: brandColorHex, queryLanguageName: queryLanguageName,
            editorLanguage: editorLanguage, connectionMode: connectionMode,
            supportsDatabaseSwitching: supportsDatabaseSwitching,
            structureEditing: structureEditing,
            capabilities: capabilities, schema: schema, editor: editor, connection: connection
        )
    }

    func withSwitchRouting(from source: PluginMetadataSnapshot) -> PluginMetadataSnapshot {
        PluginMetadataSnapshot(
            displayName: displayName, iconName: iconName, defaultPort: defaultPort,
            requiresAuthentication: requiresAuthentication, supportsForeignKeys: supportsForeignKeys,
            supportsSchemaEditing: supportsSchemaEditing, isDownloadable: isDownloadable,
            primaryUrlScheme: primaryUrlScheme, parameterStyle: parameterStyle,
            navigationModel: navigationModel, explainVariants: explainVariants,
            pathFieldRole: pathFieldRole, supportsHealthMonitor: supportsHealthMonitor,
            urlSchemes: urlSchemes, postConnectActions: postConnectActions,
            brandColorHex: brandColorHex, queryLanguageName: queryLanguageName,
            editorLanguage: editorLanguage, connectionMode: connectionMode,
            supportsDatabaseSwitching: source.supportsDatabaseSwitching,
            structureEditing: structureEditing,
            capabilities: capabilities,
            schema: SchemaInfo(
                defaultSchemaName: source.schema.defaultSchemaName,
                defaultGroupName: schema.defaultGroupName,
                tableEntityName: schema.tableEntityName,
                containerEntityName: source.schema.containerEntityName,
                schemaEntityName: source.schema.schemaEntityName,
                defaultPrimaryKeyColumn: schema.defaultPrimaryKeyColumn,
                immutableColumns: schema.immutableColumns,
                systemDatabaseNames: schema.systemDatabaseNames,
                systemSchemaNames: schema.systemSchemaNames,
                fileExtensions: schema.fileExtensions,
                fileSignatures: schema.fileSignatures,
                databaseGroupingStrategy: source.schema.databaseGroupingStrategy,
                structureColumnFields: schema.structureColumnFields,
                implicitSchemaName: source.schema.implicitSchemaName,
                rowMatchExcludedTypePrefixes: schema.rowMatchExcludedTypePrefixes,
                rowMatchTextTypePrefixes: schema.rowMatchTextTypePrefixes,
                readsUnreadableTextAsReplacement: schema.readsUnreadableTextAsReplacement,
                typedValueTypePrefixes: schema.typedValueTypePrefixes,
                systemDatabaseNamesIgnoreCase: schema.systemDatabaseNamesIgnoreCase,
                identifierRules: schema.identifierRules
            ),
            editor: editor, connection: connection
        )
    }
}

final class PluginMetadataRegistry: @unchecked Sendable {
    static let shared = PluginMetadataRegistry()

    private let lock = NSLock()
    private var snapshots: [String: PluginMetadataSnapshot] = [:]
    private var defaultSnapshots: [String: PluginMetadataSnapshot] = [:]
    private var schemeIndex: [String: String] = [:]
    private var reverseTypeIndex: [String: String] = [:]

    private init() {
        registerBuiltInDefaults()
    }

    // The curated table the app ships, before any plugin or test registers over it.
    // The live snapshots are not that table: a loaded plugin replaces its entry, and a test can
    // register a synthetic engine into the same shared registry. Anything that means to check the
    // table itself reads this instead of iterating `allRegisteredTypeIds()`.
    func builtInDefaults() -> [(typeId: String, snapshot: PluginMetadataSnapshot)] {
        Self.curatedDefaults() + registryPluginDefaults()
    }

    private func registerBuiltInDefaults() {
        for entry in builtInDefaults() {
            snapshots[entry.typeId] = entry.snapshot
            defaultSnapshots[entry.typeId] = entry.snapshot
            for scheme in entry.snapshot.urlSchemes {
                schemeIndex[scheme.lowercased()] = entry.typeId
            }
        }

        reverseTypeIndex["MariaDB"] = "MySQL"
        reverseTypeIndex["TiDB"] = "MySQL"
        reverseTypeIndex["Databend"] = "MySQL"
        reverseTypeIndex["OceanBase"] = "MySQL"
        reverseTypeIndex["Redshift"] = "PostgreSQL"
        reverseTypeIndex["CockroachDB"] = "PostgreSQL"
        reverseTypeIndex["PGlite"] = "PostgreSQL"
        reverseTypeIndex["ScyllaDB"] = "Cassandra"
        reverseTypeIndex["Turso"] = "libSQL"
        reverseTypeIndex["Presto"] = "Trino"
        reverseTypeIndex["Firebase Realtime Database"] = "Firestore"
    }

    func register(snapshot: PluginMetadataSnapshot, forTypeId typeId: String, preserveIcon: Bool = false) {
        lock.lock()
        defer { lock.unlock() }
        registerLocked(snapshot: snapshot, forTypeId: typeId, preserveIcon: preserveIcon)
    }

    // Registers an additional database type served by a multi-type plugin (Redshift,
    // CockroachDB, PGlite on the PostgreSQL plugin). A plugin's statics are per-class, so
    // they cannot express per-type facts like PGlite's disabled SSL or single-connection limit.
    // The curated built-in entry is therefore authoritative for a variant; the plugin fills the
    // EXPLAIN variants the curated entry leaves open, and supplies the editor config. A variant
    // with no curated entry falls back to deriving its snapshot from the plugin.
    func registerVariant(
        pluginSnapshot: PluginMetadataSnapshot,
        forTypeId typeId: String,
        primaryTypeId: String
    ) {
        lock.lock()
        defer { lock.unlock() }
        guard let curated = defaultSnapshots[typeId] else {
            registerLocked(snapshot: pluginSnapshot, forTypeId: typeId, preserveIcon: true)
            return
        }
        var resolved = curated.explainVariants.isEmpty && !pluginSnapshot.explainVariants.isEmpty
            ? curated.withExplainVariants(pluginSnapshot.explainVariants)
            : curated
        Self.adoptPluginEditorConfig(
            &resolved,
            pluginSnapshot: pluginSnapshot,
            curatedPrimary: defaultSnapshots[primaryTypeId]
        )
        registerLocked(snapshot: resolved, forTypeId: typeId, preserveIcon: false)
    }

    private func registerLocked(snapshot: PluginMetadataSnapshot, forTypeId typeId: String, preserveIcon: Bool) {
        var resolved = snapshot
        if preserveIcon, let existing = snapshots[typeId] {
            resolved = resolved.withBranding(from: existing)
        }
        if let registryDefault = defaultSnapshots[typeId] {
            resolved = Self.adoptingCuratedEntry(resolved, registryDefault: registryDefault, typeId: typeId)
        }
        snapshots[typeId] = resolved
        for scheme in resolved.urlSchemes {
            schemeIndex[scheme.lowercased()] = typeId
        }
    }

    // What registration keeps from the type's curated entry over what a plugin declares.
    static func adoptingCuratedEntry(
        _ snapshot: PluginMetadataSnapshot,
        registryDefault: PluginMetadataSnapshot,
        typeId: String
    ) -> PluginMetadataSnapshot {
        var resolved = snapshot.withIsDownloadable(registryDefault.isDownloadable)
        adoptCuratedCaseSensitivity(&resolved, registryDefault: registryDefault)
        adoptCuratedSystemNames(&resolved, registryDefault: registryDefault)
        adoptCuratedExplainVariants(&resolved, registryDefault: registryDefault)
        if declaresLegacySchemaOnlyRouting(resolved, registryDefault: registryDefault) {
            Logger(subsystem: "com.TablePro", category: "PluginMetadataRegistry").notice(
                "Plugin '\(typeId, privacy: .public)' declares legacy two-tier switching for a schema-only engine; applying the app's switch routing"
            )
            resolved = resolved.withSwitchRouting(from: registryDefault)
        }
        return resolved
    }

    func unregister(typeId: String) {
        lock.lock()
        defer { lock.unlock() }
        let previous = snapshots.removeValue(forKey: typeId)
        if let registryDefault = defaultSnapshots[typeId] {
            snapshots[typeId] = registryDefault
            for scheme in registryDefault.urlSchemes {
                schemeIndex[scheme.lowercased()] = typeId
            }
            return
        }
        if let previous {
            for scheme in previous.urlSchemes {
                schemeIndex.removeValue(forKey: scheme.lowercased())
            }
        }
    }

    // A raw lookup by the exact id a snapshot was registered under, for the callers that hold an
    // id rather than a type: registration itself, and iteration over `allRegisteredTypeIds()`.
    // It is deliberately not named `snapshot(forTypeId:)` any more. That spelling read as the
    // way to ask about a `DatabaseType`, so 62 call sites passed it `databaseType.pluginTypeId`
    // and every variant was answered with its primary's facts. Asking about a type is
    // `snapshot(for:)`; this overload cannot be reached from a `DatabaseType` without first
    // choosing which id you mean, which is the point.
    func snapshot(forRegisteredTypeId typeId: String) -> PluginMetadataSnapshot? {
        lock.lock()
        defer { lock.unlock() }
        return snapshots[typeId]
    }

    // The snapshot describing a database type, which for a variant is its own curated entry
    // rather than the entry of the plugin that serves it. Reaching a snapshot through
    // `pluginTypeId` asks the primary instead, which is how a Redshift tab came to be told
    // PostgreSQL's `ILIKE` folds non-ASCII, and how PGlite came to be offered the SSH, SSL,
    // Cloudflare Tunnel and SOCKS panes its own entry declares it does not support.
    // The fallback covers a type registered by a plugin with no curated entry of its own, where
    // the primary's snapshot is the only one there is.
    // This is the only way to read a snapshot for a `DatabaseType`. `pluginTypeId` answers a
    // different question, "which plugin serves this type", and belongs to driver lookup alone.
    // The entry the app ships for a type, kept after a plugin registers over it: what a driver
    // built with this app declares, against which an older loaded driver can be told apart.
    func curatedSnapshot(for databaseType: DatabaseType) -> PluginMetadataSnapshot? {
        lock.lock()
        defer { lock.unlock() }
        return defaultSnapshots[databaseType.rawValue]
    }

    // The language a type's statements are read in. A curated entry's wins, so a loaded plugin cannot move an engine the
    // app ships onto another language's looser classifier.
    func queryLanguage(for databaseType: DatabaseType) -> EditorLanguage? {
        (curatedSnapshot(for: databaseType) ?? snapshot(for: databaseType))?.editorLanguage
    }

    func snapshot(for databaseType: DatabaseType) -> PluginMetadataSnapshot? {
        lock.lock()
        defer { lock.unlock() }
        if let own = snapshots[databaseType.rawValue] { return own }
        guard let primary = reverseTypeIndex[databaseType.rawValue] else { return nil }
        return snapshots[primary]
    }

    func holdsTypedValues(typeName: String?, databaseType: DatabaseType) -> Bool {
        guard let typeName = typeName?.uppercased() else { return false }
        return snapshot(for: databaseType)?.schema.typedValueTypePrefixes.contains { typeName.hasPrefix($0) } == true
    }

    func typeId(forUrlScheme scheme: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return schemeIndex[scheme.lowercased()]
    }

    func databaseType(forUrlScheme scheme: String) -> DatabaseType? {
        guard let typeId = typeId(forUrlScheme: scheme) else { return nil }
        return DatabaseType(rawValue: typeId)
    }

    // MARK: - Dynamic Type Registration

    // For multi-type plugins: MariaDB to MySQL, Redshift to PostgreSQL.
    func registerTypeAlias(_ aliasTypeId: String, primaryTypeId: String) {
        lock.lock()
        defer { lock.unlock() }
        reverseTypeIndex[aliasTypeId] = primaryTypeId
    }

    // The inverse of `registerTypeAlias`. `unregister(typeId:)` drops a snapshot and leaves the
    // alias behind, so a test that registers one has nothing to undo it with.
    func removeTypeAlias(_ aliasTypeId: String) {
        lock.lock()
        defer { lock.unlock() }
        reverseTypeIndex.removeValue(forKey: aliasTypeId)
    }

    func allRegisteredTypeIds() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return Array(snapshots.keys).sorted()
    }

    // For multi-type plugins (MySQL serves MariaDB), maps the alias to the primary.
    // This is the answer to "which plugin serves this type", never "what is this type like".
    // A snapshot read for a `DatabaseType` belongs in `snapshot(for:)`, which asks the variant
    // first; `snapshot(forTypeId:)` is for a bare id that is already the one you want.
    func pluginTypeId(for rawValue: String) -> String {
        lock.lock()
        defer { lock.unlock() }
        return reverseTypeIndex[rawValue] ?? rawValue
    }

    func hasType(_ typeId: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return snapshots[typeId] != nil
    }

    // MARK: - Snapshot Builder

    // PluginManager registers each plugin with this at load time.
    func buildMetadataSnapshot(
        from driverType: any DriverPlugin.Type,
        isDownloadable: Bool = false
    ) -> PluginMetadataSnapshot {
        Self.metadataSnapshot(
            from: driverType,
            isDownloadable: isDownloadable,
            existing: snapshot(forRegisteredTypeId: driverType.databaseTypeId)
        )
    }

    // A capability with no DriverPlugin static is curated per type, so `existing`, the snapshot registered for the type
    // before this plugin, carries it over, or registration resets it to the struct default. The plugin cannot be asked:
    // a stale one without the property crashes with EXC_BAD_INSTRUCTION (missing witness table entry).
    static func metadataSnapshot(
        from driverType: any DriverPlugin.Type,
        isDownloadable: Bool,
        existing existingSnapshot: PluginMetadataSnapshot?
    ) -> PluginMetadataSnapshot {
        let parameterStyle = driverType.parameterStyle
        let schemes = driverType.urlSchemes
        let primaryScheme = schemes.first ?? driverType.databaseTypeId.lowercased()
        let pluginFields = driverType.additionalConnectionFields.filter {
            // Kafka releases before the shared timeout setting exposed a second control under
            // this id. An installed old bundle still registers its metadata over the curated
            // snapshot, so retire the field here too while its saved value migrates in the model.
            driverType.databaseTypeId != "Kafka" || $0.id != "kafkaConnectTimeout"
        }

        // The app reads the Schema Registry fields itself, so an older bundle keeps the curated ones.
        let declared = Set(pluginFields.map(\.id))
        let additionalConnectionFields = pluginFields
            + (existingSnapshot?.connection.additionalConnectionFields ?? []).filter {
                SchemaRegistryConnectionField.all.contains($0.id) && !declared.contains($0.id)
            }

        return PluginMetadataSnapshot(
            displayName: driverType.databaseDisplayName,
            iconName: driverType.iconName,
            defaultPort: driverType.defaultPort,
            requiresAuthentication: driverType.requiresAuthentication,
            supportsForeignKeys: driverType.supportsForeignKeys,
            supportsSchemaEditing: driverType.supportsSchemaEditing,
            isDownloadable: isDownloadable,
            primaryUrlScheme: primaryScheme,
            parameterStyle: parameterStyle,
            navigationModel: driverType.navigationModel,
            explainVariants: driverType.explainVariants,
            pathFieldRole: driverType.pathFieldRole,
            supportsHealthMonitor: driverType.supportsHealthMonitor,
            urlSchemes: schemes,
            postConnectActions: driverType.postConnectActions,
            brandColorHex: driverType.brandColorHex,
            queryLanguageName: driverType.queryLanguageName,
            editorLanguage: driverType.editorLanguage,
            connectionMode: driverType.connectionMode,
            supportsDatabaseSwitching: driverType.supportsDatabaseSwitching,
            structureEditing: existingSnapshot?.structureEditing ?? SchemaEditingSupport(),
            capabilities: PluginMetadataSnapshot.CapabilityFlags(
                supportsSchemaSwitching: driverType.supportsSchemaSwitching,
                schemaSwitchScopesUnqualifiedNames: driverType.schemaSwitchScopesUnqualifiedNames,
                statementsCanSwitchDatabase: driverType.statementsCanSwitchDatabase,
                supportsImport: driverType.supportsImport,
                supportsExport: driverType.supportsExport,
                supportsSSH: driverType.supportsSSH,
                supportsSSL: driverType.supportsSSL,
                supportsCascadeDrop: driverType.supportsCascadeDrop,
                supportsForeignKeyDisable: driverType.supportsForeignKeyDisable,
                supportsReadOnlyMode: driverType.supportsReadOnlyMode,
                supportsQueryProgress: driverType.supportsQueryProgress,
                requiresReconnectForDatabaseSwitch: driverType.requiresReconnectForDatabaseSwitch,
                supportsDropDatabase: driverType.supportsDropDatabase,
                supportsRenameTable: driverType.supportsRenameTable,
                supportsRenameView: driverType.supportsRenameView,
                supportsRenameDatabase: driverType.supportsRenameDatabase,
                supportsRenameSchema: driverType.supportsRenameSchema,
                supportsDocumentEditing: driverType.supportsDocumentEditing,
                supportsFieldRemoval: driverType.supportsFieldRemoval,
                supportsDropSchema: driverType.supportsDropSchema,
                supportsCreateSchema: driverType.supportsCreateSchema,
                supportsSchemaOwner: driverType.supportsSchemaOwner,
                supportsSchemaPrivileges: driverType.supportsSchemaPrivileges,
                supportsAddColumn: driverType.supportsAddColumn,
                supportsModifyColumn: driverType.supportsModifyColumn,
                supportsDropColumn: driverType.supportsDropColumn,
                supportsRenameColumn: driverType.supportsRenameColumn,
                supportsAddIndex: driverType.supportsAddIndex,
                supportsDropIndex: driverType.supportsDropIndex,
                supportsModifyPrimaryKey: driverType.supportsModifyPrimaryKey,
                supportsTriggers: driverType.supportsTriggers,
                supportsTriggerEditing: driverType.supportsTriggerEditing,
                supportsCheckConstraints: driverType.supportsCheckConstraints,
                supportsCheckConstraintEditing: driverType.supportsCheckConstraintEditing,
                supportsGeneratedColumns: driverType.supportsGeneratedColumns,
                supportsRoutines: driverType.supportsRoutines,
                supportsDatabaseTriggerBrowse: driverType.supportsDatabaseTriggerBrowse,
                supportsUserDefinedTypeBrowse: driverType.supportsUserDefinedTypeBrowse,
                defaultSSLMode: existingSnapshot?.capabilities.defaultSSLMode ?? .disabled,
                supportsOpportunisticTLS: existingSnapshot?.capabilities.supportsOpportunisticTLS ?? true,
                tlsImpliedPorts: existingSnapshot?.capabilities.tlsImpliedPorts ?? [],
                verifiesServerWithSystemTrust: existingSnapshot?.capabilities
                    .verifiesServerWithSystemTrust ?? false,
                requestedTLSVerifiesIdentity: existingSnapshot?.capabilities
                    .requestedTLSVerifiesIdentity ?? false,
                supportsClientCertificates: existingSnapshot?.capabilities.supportsClientCertificates ?? true,
                supportsClientKeyPassphrase: existingSnapshot?.capabilities.supportsClientKeyPassphrase ?? false,
                supportsConnectionPooling: existingSnapshot?.capabilities.supportsConnectionPooling ?? true,
                pooledDriversShareOneSession: existingSnapshot?.capabilities
                    .pooledDriversShareOneSession ?? false,
                authenticationIsDatabaseScoped: existingSnapshot?.capabilities
                    .authenticationIsDatabaseScoped ?? false,
                browsingRequiresSelectedDatabase: existingSnapshot?.capabilities
                    .browsingRequiresSelectedDatabase ?? false,
                pagination: existingSnapshot?.capabilities.pagination ?? .offset,
                seeksKeyedPages: existingSnapshot?.capabilities.seeksKeyedPages ?? false,
                exactRowCountIsFullScan: existingSnapshot?.capabilities.exactRowCountIsFullScan ?? false,
                supportsColumnSort: existingSnapshot?.capabilities.supportsColumnSort ?? true,
                sortsTiesByPrimaryKey: existingSnapshot?.capabilities.sortsTiesByPrimaryKey ?? true,
                supportsMatchAnyFilters: existingSnapshot?.capabilities.supportsMatchAnyFilters ?? true,
                regexFilters: existingSnapshot?.capabilities.regexFilters ?? .dialect,
                supportsRawFilter: existingSnapshot?.capabilities.supportsRawFilter ?? true,
                columnsAreSampled: existingSnapshot?.capabilities.columnsAreSampled ?? false,
                patternFiltersReadAnyColumn: existingSnapshot?.capabilities.patternFiltersReadAnyColumn ?? false,
                filtersTypedByReadRows: existingSnapshot?.capabilities.filtersTypedByReadRows ?? false,
                isEngineReadOnly: existingSnapshot?.capabilities.isEngineReadOnly ?? false,
                localFilePathField: existingSnapshot?.capabilities.localFilePathField,
                serverEndpointFields: existingSnapshot?.capabilities.serverEndpointFields,
                fieldsRequiringDriverSupport: existingSnapshot?.capabilities.fieldsRequiringDriverSupport ?? [],
                newDatabaseFileExtensions: existingSnapshot?.capabilities.newDatabaseFileExtensions ?? [],
                supportsRemoteDatabaseFile: existingSnapshot?.capabilities
                    .supportsRemoteDatabaseFile ?? false,
                supportsRemoteDatabaseSession: existingSnapshot?.capabilities
                    .supportsRemoteDatabaseSession ?? false,
                takesFileEncryptionKey: existingSnapshot?.capabilities.takesFileEncryptionKey ?? false,
                supportsPrincipalConnectionLimit: existingSnapshot?.capabilities
                    .supportsPrincipalConnectionLimit ?? true,
                supportsPrincipalPassword: existingSnapshot?.capabilities.supportsPrincipalPassword ?? true,
                supportsRoleLogin: existingSnapshot?.capabilities.supportsRoleLogin ?? true,
                largeValueFunctions: existingSnapshot?.capabilities.largeValueFunctions,
                leavesColumnsOutOfStar: existingSnapshot?.capabilities.leavesColumnsOutOfStar ?? false,
                readsCheckListsFromDDL: existingSnapshot?.capabilities.readsCheckListsFromDDL ?? true,
                hostNamesInstance: existingSnapshot?.capabilities.hostNamesInstance ?? false,
                readOnlyEnforcement: existingSnapshot?.capabilities.readOnlyEnforcement ?? .loginPrivileges,
                statementPolicyInDriver: existingSnapshot?.capabilities.statementPolicyInDriver ?? false,
                dataCommands: existingSnapshot?.capabilities.dataCommands
            ),
            schema: PluginMetadataSnapshot.SchemaInfo(
                defaultSchemaName: driverType.defaultSchemaName,
                defaultGroupName: driverType.defaultGroupName,
                tableEntityName: driverType.tableEntityName,
                containerEntityName: driverType.containerEntityName,
                schemaEntityName: driverType.schemaEntityName,
                defaultPrimaryKeyColumn: driverType.defaultPrimaryKeyColumn,
                immutableColumns: driverType.immutableColumns,
                systemDatabaseNames: driverType.systemDatabaseNames,
                systemSchemaNames: driverType.systemSchemaNames,
                fileExtensions: driverType.fileExtensions,
                fileSignatures: existingSnapshot?.schema.fileSignatures ?? [],
                databaseGroupingStrategy: driverType.databaseGroupingStrategy,
                structureColumnFields: driverType.structureColumnFields,
                implicitSchemaName: existingSnapshot?.schema.implicitSchemaName,
                rowMatchExcludedTypePrefixes: existingSnapshot?.schema.rowMatchExcludedTypePrefixes ?? [],
                rowMatchTextTypePrefixes: existingSnapshot?.schema.rowMatchTextTypePrefixes ?? [],
                readsUnreadableTextAsReplacement: existingSnapshot?.schema.readsUnreadableTextAsReplacement ?? false,
                typedValueTypePrefixes: existingSnapshot?.schema.typedValueTypePrefixes ?? [],
                systemDatabaseNamesIgnoreCase: existingSnapshot?.schema.systemDatabaseNamesIgnoreCase ?? false,
                identifierRules: existingSnapshot?.schema.identifierRules
            ),
            editor: PluginMetadataSnapshot.EditorConfig(
                sqlDialect: driverType.sqlDialect,
                statementCompletions: driverType.statementCompletions,
                columnTypesByCategory: driverType.columnTypesByCategory
            ),
            connection: PluginMetadataSnapshot.ConnectionConfig(
                additionalConnectionFields: additionalConnectionFields,
                category: existingSnapshot?.connection.category ?? .other,
                tagline: existingSnapshot?.connection.tagline ?? "",
                hidesBuiltInPassword: existingSnapshot?.connection.hidesBuiltInPassword ?? false,
                hidesBuiltInDatabase: existingSnapshot?.connection.hidesBuiltInDatabase ?? false,
                defaultUnixSocketPath: existingSnapshot?.connection.defaultUnixSocketPath,
                defaultLocalSocketPath: existingSnapshot?.connection.defaultLocalSocketPath,
                defaultHost: existingSnapshot?.connection.defaultHost
            )
        )
    }

    func allFileExtensions() -> [String: String] {
        lock.lock()
        defer { lock.unlock() }
        var result: [String: String] = [:]
        for (typeId, snapshot) in snapshots {
            for ext in snapshot.schema.fileExtensions {
                let key = ext.lowercased()
                if result[key] == nil {
                    result[key] = typeId
                }
            }
        }
        return result
    }

    func allFileSignatures() -> [String: [DatabaseFileSignature]] {
        lock.lock()
        defer { lock.unlock() }
        var result: [String: [DatabaseFileSignature]] = [:]
        for (typeId, snapshot) in snapshots where !snapshot.schema.fileSignatures.isEmpty {
            result[typeId] = snapshot.schema.fileSignatures
        }
        return result
    }

    func allUrlSchemes() -> [String: String] {
        lock.lock()
        defer { lock.unlock() }
        return schemeIndex
    }
}
