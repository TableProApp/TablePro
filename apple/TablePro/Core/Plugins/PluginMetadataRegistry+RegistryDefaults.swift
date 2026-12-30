//
//  PluginMetadataRegistry+RegistryDefaults.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension PluginMetadataRegistry {
    // SQL Server refuses `=` on these (Msg 402 for `ntext`, `text`, `image` and `xml`, 403 for the spatial types), so
    // a keyless match compares them through a cast, which is exact for each. A `hierarchyid` reads as its bytes, which
    // the cast to `varbinary(max)` compares without an implicit conversion back to the type.
    static let mssqlRowMatchTextTypePrefixes = ["NTEXT", "TEXT", "XML", "IMAGE", "GEOGRAPHY", "GEOMETRY", "HIERARCHYID"]

    // Measured on ClickHouse 25.8: a JSON value or a NaN never equals the text it was read as, and concat() of it does.
    static let clickhouseRowMatchTextTypePrefixes = [
        "JSON", "OBJECT(", "DYNAMIC", "FLOAT", "BFLOAT16", "NULLABLE(FLOAT", "NULLABLE(BFLOAT16",
    ]

    // `sql_variant` refuses `=` too (Msg 206), and no cast keeps its base type: the integer `1` and the string `N'1'`
    // cast to the same text, so a keyless match on it could pick either row.
    static let mssqlRowMatchExcludedTypePrefixes = ["SQL_VARIANT"]

    // Oracle cannot compare a LOB, `LONG`, `LONG RAW`, `BFILE`, `XMLTYPE`, `JSON`, `VECTOR` or spatial value with `=`
    // (ORA-22848 on a CLOB), so a keyless match leaves them out. Matched against the bare type name, which an
    // owner-qualified column such as `"MDSYS"."SDO_GEOMETRY"` classifies by.
    static let oracleRowMatchExcludedTypePrefixes = [
        "CLOB", "NCLOB", "BLOB", "LONG", "BFILE", "XMLTYPE", "JSON", "VECTOR", "SDO_"
    ]

    // DM8 8.1 answers -6105 for `=` on a binary LOB and -6108 for a bound value against a text LOB, so a keyless match
    // cannot compare them.
    static let damengRowMatchExcludedTypePrefixes = [
        "CLOB", "NCLOB", "TEXT", "LONGVARCHAR", "BLOB", "IMAGE", "LONGVARBINARY", "BFILE"
    ]

    // swiftlint:disable function_body_length
    func registryPluginDefaults() -> [(typeId: String, snapshot: PluginMetadataSnapshot)] {
        let (
            clickhouseDialect, clickhouseColumnTypes, mssqlDialect, mssqlColumnTypes,
            damengDialect, damengCompletions, damengColumnTypes,
            duckdbDialect, duckdbColumnTypes,
            cassandraDialect, cassandraColumnTypes, cassandraCapabilities, mongoCompletions, mongoColumnTypes,
            etcdCompletions, redisCompletions, redisColumnTypes, d1Dialect, d1ColumnTypes
        ) = registryDefaultIngredients()
        // libSQL and Turso share this dialect, but only D1 refuses a LIKE pattern past 50 bytes, as its plugin says.
        let cloudflareD1Dialect = d1Dialect.withLikePatternByteLimit(50)

        return [
            ("MongoDB", PluginMetadataSnapshot(
                displayName: "MongoDB", iconName: "mongodb-icon", defaultPort: 27_017,
                requiresAuthentication: false, supportsForeignKeys: false, supportsSchemaEditing: true,
                isDownloadable: true, primaryUrlScheme: "mongodb", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [], pathFieldRole: .database,
                supportsHealthMonitor: true, urlSchemes: ["mongodb", "mongodb+srv"], postConnectActions: [],
                brandColorHex: "#00ED63",
                queryLanguageName: "MQL", editorLanguage: .javascript,
                connectionMode: .network, supportsDatabaseSwitching: true,
                structureEditing: SchemaEditingSupport(
                    structureEdits: StructureObjectEditMatrix([
                        .table: [.addColumn, .renameColumn, .dropColumn, .addIndex, .dropIndex]
                    ])
                ),
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: false,
                    supportsImport: true,
                    supportsExport: true,
                    supportsSSH: true,
                    supportsSSL: true,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: false,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: true,
                    supportsRenameTable: true,
                    supportsDocumentEditing: true,
                    supportsFieldRemoval: true,
                    supportsAddColumn: false,
                    supportsAddIndex: false,
                    supportsDropIndex: false,
                    supportsOpportunisticTLS: false,
                    supportsClientKeyPassphrase: true,
                    authenticationIsDatabaseScoped: true,
                    columnsAreSampled: true,
                    patternFiltersReadAnyColumn: true,
                    filtersTypedByReadRows: true,
                    readOnlyEnforcement: .clientGuard,
                    statementPolicyInDriver: true,
                    dataCommands: Self.mongoDBDataCommands
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "main",
                    tableEntityName: "Collections",
                    containerEntityName: "Database",
                    defaultPrimaryKeyColumn: "_id",
                    immutableColumns: ["_id"],
                    systemDatabaseNames: ["admin", "local", "config"],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .flat,
                    structureColumnFields: [.name, .type, .nullable]
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: nil,
                    statementCompletions: mongoCompletions,
                    columnTypesByCategory: mongoColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [
                        ConnectionField(
                            id: "mongoHosts",
                            label: "Hosts",
                            placeholder: "localhost:27017",
                            fieldType: .hostList,
                            section: .connection
                        ),
                        ConnectionField(
                            id: "mongoAuthSource", label: "Auth Database", placeholder: "admin"
                        ),
                        ConnectionField(
                            id: "mongoReadPreference",
                            label: "Read Preference",
                            fieldType: .dropdown(options: [
                                .init(value: "", label: "Default"),
                                .init(value: "primary", label: "Primary"),
                                .init(value: "primaryPreferred", label: "Primary Preferred"),
                                .init(value: "secondary", label: "Secondary"),
                                .init(value: "secondaryPreferred", label: "Secondary Preferred"),
                                .init(value: "nearest", label: "Nearest")
                            ])
                        ),
                        ConnectionField(
                            id: "mongoWriteConcern",
                            label: "Write Concern",
                            fieldType: .dropdown(options: [
                                .init(value: "", label: "Default"),
                                .init(value: "majority", label: "Majority"),
                                .init(value: "1", label: "1"),
                                .init(value: "2", label: "2"),
                                .init(value: "3", label: "3")
                            ])
                        ),
                        ConnectionField(
                            id: "mongoUseSrv",
                            label: "Use SRV Record",
                            defaultValue: "false",
                            fieldType: .toggle,
                            section: .advanced
                        ),
                        ConnectionField(
                            id: "mongoAuthMechanism",
                            label: "Auth Mechanism",
                            fieldType: .dropdown(options: [
                                .init(value: "", label: "Default"),
                                .init(value: "SCRAM-SHA-1", label: "SCRAM-SHA-1"),
                                .init(value: "SCRAM-SHA-256", label: "SCRAM-SHA-256"),
                                .init(value: "MONGODB-X509", label: "X.509"),
                                .init(value: "MONGODB-AWS", label: "AWS IAM")
                            ]),
                            section: .authentication
                        ),
                        ConnectionField(
                            id: "mongoAWSSessionToken",
                            label: "AWS Session Token",
                            fieldType: .secure,
                            section: .authentication,
                            visibleWhen: FieldVisibilityRule(fieldId: "mongoAuthMechanism", values: ["MONGODB-AWS"])
                        ),
                        ConnectionField(
                            id: "mongoReplicaSet",
                            label: "Replica Set",
                            section: .advanced
                        ),
                        ConnectionField(
                            id: "mongoUuidRepresentation",
                            label: String(localized: "Legacy UUID Encoding"),
                            fieldType: .dropdown(options: [
                                .init(value: "", label: String(localized: "Do Not Decode")),
                                .init(value: "javaLegacy", label: "Java"),
                                .init(value: "csharpLegacy", label: "C#"),
                                .init(value: "pythonLegacy", label: "Python")
                            ]),
                            section: .advanced
                        )
                    ],
                    category: .document,
                    tagline: String(localized: "JSON-style document database")
                )
            )),
            ("Redis", PluginMetadataSnapshot(
                displayName: "Redis", iconName: "redis-icon", defaultPort: 6_379,
                requiresAuthentication: false, supportsForeignKeys: false, supportsSchemaEditing: false,
                isDownloadable: true, primaryUrlScheme: "redis", parameterStyle: .questionMark,
                navigationModel: .inPlace, explainVariants: [], pathFieldRole: .databaseIndex,
                supportsHealthMonitor: true, urlSchemes: ["redis", "rediss"],
                postConnectActions: [.selectDatabaseFromConnectionField(fieldId: "redisDatabase")],
                brandColorHex: "#DC382D",
                queryLanguageName: "Redis CLI", editorLanguage: .bash,
                connectionMode: .network, supportsDatabaseSwitching: false,
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: false,
                    supportsImport: false,
                    supportsExport: true,
                    supportsSSH: true,
                    supportsSSL: true,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: false,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: false,
                    supportsOpportunisticTLS: false,
                    supportsColumnSort: false,
                    readOnlyEnforcement: .clientGuard,
                    dataCommands: Self.redisDataCommands
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "db0",
                    tableEntityName: "Databases",
                    containerEntityName: "Database",
                    defaultPrimaryKeyColumn: "Key",
                    immutableColumns: [],
                    systemDatabaseNames: [],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .flat,
                    structureColumnFields: [.name, .type, .nullable]
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: nil,
                    statementCompletions: redisCompletions,
                    columnTypesByCategory: redisColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [
                        ConnectionField(
                            id: "redisMode",
                            label: String(localized: "Connection Mode"),
                            defaultValue: "standalone",
                            fieldType: .dropdown(options: [
                                .init(value: "standalone", label: String(localized: "Standalone")),
                                .init(value: "sentinel", label: String(localized: "Sentinel")),
                                .init(value: "cluster", label: String(localized: "Cluster")),
                            ]),
                            section: .connection
                        ),
                        ConnectionField(
                            id: "redisSentinelHosts",
                            label: String(localized: "Sentinel Nodes"),
                            placeholder: "127.0.0.1:26379",
                            required: true,
                            fieldType: .hostList,
                            section: .connection,
                            visibleWhen: FieldVisibilityRule(fieldId: "redisMode", values: ["sentinel"])
                        ),
                        ConnectionField(
                            id: "redisSentinelMasterName",
                            label: String(localized: "Primary Group Name"),
                            placeholder: "mymaster",
                            required: true,
                            defaultValue: "mymaster",
                            section: .connection,
                            visibleWhen: FieldVisibilityRule(fieldId: "redisMode", values: ["sentinel"])
                        ),
                        ConnectionField(
                            id: "redisClusterHosts",
                            label: String(localized: "Cluster Seed Nodes"),
                            placeholder: "127.0.0.1:6379",
                            required: true,
                            fieldType: .hostList,
                            section: .connection,
                            visibleWhen: FieldVisibilityRule(fieldId: "redisMode", values: ["cluster"])
                        ),
                        ConnectionField(
                            id: "redisSentinelUsername",
                            label: String(localized: "Sentinel Username"),
                            section: .authentication,
                            visibleWhen: FieldVisibilityRule(fieldId: "redisMode", values: ["sentinel"])
                        ),
                        ConnectionField(
                            id: "redisSentinelPassword",
                            label: String(localized: "Sentinel Password"),
                            fieldType: .secure,
                            section: .authentication,
                            visibleWhen: FieldVisibilityRule(fieldId: "redisMode", values: ["sentinel"])
                        ),
                        ConnectionField(
                            id: "redisDatabase",
                            label: String(localized: "Database Index"),
                            defaultValue: "0",
                            fieldType: .stepper(range: ConnectionField.IntRange(0...(Int(Int32.max) - 1))),
                            visibleWhen: FieldVisibilityRule(
                                fieldId: "redisMode",
                                values: ["standalone", "sentinel"]
                            )
                        ),
                        ConnectionField(
                            id: "redisSeparator",
                            label: String(localized: "Key Separator"),
                            defaultValue: ":",
                            fieldType: .text,
                            section: .advanced
                        ),
                    ] + AWSAuthFields.standard() + [AWSAuthFields.elastiCacheReplicationGroupField()],
                    category: .keyValue,
                    tagline: String(localized: "In-memory data store and cache"),
                    hidesBuiltInDatabase: true,
                    defaultUnixSocketPath: "/var/run/redis/redis.sock"
                )
            )),
            ("SQL Server", PluginMetadataSnapshot(
                displayName: "SQL Server", iconName: "mssql-icon", defaultPort: 1_433,
                requiresAuthentication: true, supportsForeignKeys: true, supportsSchemaEditing: true,
                isDownloadable: true, primaryUrlScheme: "sqlserver", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [], pathFieldRole: .database,
                supportsHealthMonitor: true, urlSchemes: ["sqlserver", "mssql"],
                postConnectActions: [.selectDatabaseFromLastSession, .selectSchemaFromLastSession],
                brandColorHex: "#E34517",
                queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .network, supportsDatabaseSwitching: true,
                structureEditing: SchemaEditingSupport(foreignKeyEdit: .alter),
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: true,
                    schemaSwitchScopesUnqualifiedNames: false,
                    supportsImport: true,
                    supportsExport: true,
                    supportsSSH: true,
                    supportsSSL: true,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: true,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: true,
                    supportsRenameTable: true,
                    supportsRenameView: true,
                    supportsDropSchema: true,
                    supportsTriggers: true,
                    supportsTriggerEditing: true,
                    supportsCheckConstraints: true,
                    supportsCheckConstraintEditing: true,
                    supportsRoutines: true,
                    supportsDatabaseTriggerBrowse: true,
                    supportsUserDefinedTypeBrowse: true,
                    defaultSSLMode: .preferred,
                    verifiesServerWithSystemTrust: true,
                    supportsClientCertificates: false,
                    fieldsRequiringDriverSupport: ["entraSignIn"],
                    supportsPrincipalConnectionLimit: false,
                    supportsRoleLogin: false,
                    readsCheckListsFromDDL: false,
                    hostNamesInstance: true
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "dbo",
                    defaultGroupName: "main",
                    tableEntityName: "Tables",
                    containerEntityName: "Database",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [],
                    systemDatabaseNames: ["master", "tempdb", "model", "msdb"],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .bySchema,
                    structureColumnFields: [.name, .type, .nullable, .defaultValue, .autoIncrement, .comment],
                    rowMatchExcludedTypePrefixes: Self.mssqlRowMatchExcludedTypePrefixes,
                    rowMatchTextTypePrefixes: Self.mssqlRowMatchTextTypePrefixes,
                    readsUnreadableTextAsReplacement: true,
                    typedValueTypePrefixes: Self.mssqlRowMatchExcludedTypePrefixes
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: mssqlDialect,
                    statementCompletions: [],
                    columnTypesByCategory: mssqlColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [
                        ConnectionField(
                            id: "mssqlAuthMethod",
                            label: String(localized: "Authentication"),
                            defaultValue: "sql",
                            fieldType: .dropdown(options: [
                                .init(value: "sql", label: "SQL Server Authentication"),
                                .init(value: "windows", label: "Windows Authentication (Kerberos)"),
                                .init(value: "entra", label: String(localized: "Microsoft Entra ID"))
                            ]),
                            section: .authentication
                        ),
                        ConnectionField(
                            id: "mssqlKerberosPrincipal",
                            label: String(localized: "Kerberos Principal"),
                            placeholder: "user@REALM.COM",
                            section: .authentication,
                            visibleWhen: FieldVisibilityRule(fieldId: "mssqlAuthMethod", values: ["windows"])
                        ).withHidesUsername(true),
                        ConnectionField(
                            id: "mssqlKerberosPassword",
                            label: String(localized: "Password"),
                            fieldType: .secure,
                            section: .authentication,
                            hidesPassword: true,
                            visibleWhen: FieldVisibilityRule(fieldId: "mssqlAuthMethod", values: ["windows"])
                        ),
                        ConnectionField(
                            id: "mssqlSchema", label: "Schema", placeholder: "dbo", defaultValue: "dbo"
                        )
                    ] + EntraAuthFields.browserOrToken(gatedBy: "mssqlAuthMethod", value: "entra"),
                    category: .relational,
                    tagline: String(localized: "Microsoft's enterprise SQL database")
                )
            )),
            ("Teradata", PluginMetadataSnapshot(
                displayName: "Teradata", iconName: "teradata-icon", defaultPort: 1_025,
                requiresAuthentication: true, supportsForeignKeys: true, supportsSchemaEditing: true,
                isDownloadable: true, primaryUrlScheme: "teradata", parameterStyle: .questionMark,
                navigationModel: .standard,
                explainVariants: [ExplainVariant(id: "explain", label: "EXPLAIN", sqlPrefix: "EXPLAIN", format: .plainText)],
                pathFieldRole: .database,
                supportsHealthMonitor: false, urlSchemes: ["teradata"],
                postConnectActions: [],
                brandColorHex: "#F37440",
                queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .network, supportsDatabaseSwitching: true,
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: false,
                    supportsImport: true,
                    supportsExport: true,
                    supportsSSH: true,
                    supportsSSL: true,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: true,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: false,
                    supportsRenameTable: true,
                    supportsRenameView: true,
                    supportsRenameColumn: false,
                    supportsRoutines: true,
                    supportsDatabaseTriggerBrowse: true,
                    defaultSSLMode: .disabled,
                    supportsClientCertificates: false
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "main",
                    tableEntityName: "Tables",
                    containerEntityName: "Database",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [],
                    systemDatabaseNames: [
                        "DBC", "Sys", "SysAdmin", "SystemFe", "SYSLIB", "SYSUDTLIB", "SYSSPATIAL",
                        "TD_SYSFNLIB", "TD_SERVER_DB", "TDStats", "TDMaps", "TDQCD", "SQLJ",
                        "Sys_Calendar", "dbcmngr", "tdwm", "viewpoint", "console", "PUBLIC", "All", "Default",
                    ],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .byDatabase,
                    structureColumnFields: [.name, .type, .nullable, .defaultValue, .autoIncrement, .comment],
                    systemDatabaseNamesIgnoreCase: true
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: SQLDialectDescriptor(
                        identifierQuote: "\"",
                        keywords: [
                            "SELECT", "FROM", "WHERE", "JOIN", "INNER", "LEFT", "RIGHT", "OUTER", "CROSS", "FULL",
                            "ON", "AND", "OR", "NOT", "IN", "LIKE", "BETWEEN", "AS", "SAMPLE",
                            "ORDER", "BY", "GROUP", "HAVING", "TOP", "QUALIFY", "WITH", "RECURSIVE",
                            "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
                            "CREATE", "ALTER", "DROP", "TABLE", "INDEX", "VIEW", "DATABASE", "USER", "MACRO",
                            "PROCEDURE", "PRIMARY", "KEY", "UNIQUE", "INDEX", "PARTITION", "BY", "HASH", "RANGE_N",
                            "CASE_N", "NULL", "IS", "ASC", "DESC", "DISTINCT", "ALL", "ANY",
                            "CASE", "WHEN", "THEN", "ELSE", "END", "COALESCE", "NULLIF",
                            "UNION", "INTERSECT", "EXCEPT", "MINUS",
                            "OVER", "ROW_NUMBER", "RANK", "DENSE_RANK", "HELP", "SHOW", "EXPLAIN", "COLLECT",
                            "STATISTICS", "VOLATILE", "MULTISET", "SET", "GLOBAL", "TEMPORARY", "AS", "LOCKING",
                            "FOR", "ACCESS",
                        ],
                        functions: [
                            "COUNT", "SUM", "AVG", "MIN", "MAX", "CAST", "TRIM", "SUBSTRING", "SUBSTR",
                            "CHARACTER_LENGTH", "CHAR_LENGTH", "COALESCE", "NULLIFZERO", "ZEROIFNULL",
                            "CURRENT_DATE", "CURRENT_TIME", "CURRENT_TIMESTAMP", "EXTRACT", "ADD_MONTHS",
                            "UPPER", "LOWER", "OREPLACE", "OTRANSLATE", "INDEX", "POSITION", "SOUNDEX",
                        ],
                        dataTypes: [
                            "BYTEINT", "SMALLINT", "INTEGER", "BIGINT", "DECIMAL", "NUMERIC", "NUMBER",
                            "FLOAT", "REAL", "DOUBLE PRECISION",
                            "CHAR", "VARCHAR", "LONG VARCHAR", "CLOB",
                            "BYTE", "VARBYTE", "BLOB",
                            "DATE", "TIME", "TIMESTAMP", "INTERVAL", "PERIOD",
                            "JSON", "XML", "ST_GEOMETRY",
                        ],
                        autoLimitStyle: .top,
                        caseSensitivityStyle: .unsupported,
                        textCastTypeName: nil,
                        functionNamesAreCaseInsensitive: true,
                        typeNamesAreCaseInsensitive: true
                    ),
                    statementCompletions: [],
                    columnTypesByCategory: [
                        "Integer": ["BYTEINT", "SMALLINT", "INTEGER", "BIGINT"],
                        "Float": ["FLOAT", "REAL", "DOUBLE PRECISION", "DECIMAL", "NUMERIC", "NUMBER"],
                        "String": ["CHAR", "VARCHAR", "LONG VARCHAR", "CLOB"],
                        "Date": ["DATE", "TIME", "TIMESTAMP", "TIME WITH TIME ZONE", "TIMESTAMP WITH TIME ZONE"],
                        "Binary": ["BYTE", "VARBYTE", "BLOB"],
                        "Interval": [
                            "INTERVAL YEAR", "INTERVAL MONTH", "INTERVAL DAY", "INTERVAL HOUR", "INTERVAL MINUTE",
                            "INTERVAL SECOND",
                        ],
                        "Other": ["JSON", "XML", "PERIOD(DATE)", "PERIOD(TIMESTAMP)", "UDT"],
                    ]
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [
                        ConnectionField(
                            id: "teradataLogMech", label: "Logon Mechanism", placeholder: "TD2", defaultValue: "TD2"),
                        ConnectionField(
                            id: "teradataTMode", label: "Transaction Mode", placeholder: "DEFAULT", defaultValue: "DEFAULT"),
                    ],
                    category: .relational,
                    tagline: String(localized: "Teradata Vantage data warehouse")
                )
            )),
            ("Oracle", PluginMetadataSnapshot(
                displayName: "Oracle", iconName: "oracle-icon", defaultPort: 1_521,
                requiresAuthentication: true, supportsForeignKeys: true, supportsSchemaEditing: true,
                isDownloadable: false, primaryUrlScheme: "oracle", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [], pathFieldRole: .serviceName,
                supportsHealthMonitor: true, urlSchemes: ["oracle"],
                postConnectActions: [.selectSchemaFromLastSession],
                brandColorHex: "#C3160B",
                queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .network, supportsDatabaseSwitching: false,
                structureEditing: SchemaEditingSupport(columnReorder: .alter, foreignKeyEdit: .alter),
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: true,
                    schemaSwitchScopesUnqualifiedNames: true,
                    supportsImport: true,
                    supportsExport: true,
                    supportsSSH: true,
                    supportsSSL: true,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: true,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: false,
                    supportsRenameTable: true,
                    supportsRenameView: true,
                    supportsTriggers: true,
                    supportsTriggerEditing: true,
                    supportsRoutines: true,
                    supportsDatabaseTriggerBrowse: true,
                    supportsOpportunisticTLS: false,
                    verifiesServerWithSystemTrust: true,
                    supportsPrincipalConnectionLimit: false,
                    supportsRoleLogin: false
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "",
                    defaultGroupName: "main",
                    tableEntityName: "Tables",
                    containerEntityName: "Schema",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [],
                    systemDatabaseNames: PluginMetadataRegistry.oracleSystemSchemaNames,
                    systemSchemaNames: PluginMetadataRegistry.oracleSystemSchemaNames,
                    fileExtensions: [],
                    databaseGroupingStrategy: .hierarchicalSchema,
                    structureColumnFields: [.name, .type, .nullable, .defaultValue, .autoIncrement, .comment],
                    rowMatchExcludedTypePrefixes: Self.oracleRowMatchExcludedTypePrefixes,
                    identifierRules: .oracle
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: Self.oracleDialect,
                    statementCompletions: [],
                    columnTypesByCategory: Self.oracleColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: Self.oracleConnectionFields,
                    category: .relational,
                    tagline: String(localized: "Enterprise SQL with PL/SQL")
                )
            )),
            ("Dameng", PluginMetadataSnapshot(
                displayName: "Dameng DM8", iconName: "cylinder", defaultPort: 5_236,
                requiresAuthentication: true, supportsForeignKeys: true, supportsSchemaEditing: true,
                isDownloadable: true, primaryUrlScheme: "dm", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [
                    ExplainVariant(id: "plan", label: "Plan", sqlPrefix: "EXPLAIN", format: .damengText)
                ],
                pathFieldRole: .database,
                supportsHealthMonitor: true, urlSchemes: ["dm"],
                postConnectActions: [.selectSchemaFromLastSession],
                brandColorHex: "#C60018",
                queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .network, supportsDatabaseSwitching: false,
                structureEditing: SchemaEditingSupport(foreignKeyEdit: .alter),
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: true,
                    schemaSwitchScopesUnqualifiedNames: true,
                    supportsImport: true,
                    supportsExport: true,
                    supportsSSH: true,
                    supportsSSL: true,
                    supportsCascadeDrop: true,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: true,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: false,
                    supportsRenameTable: true,
                    supportsRenameView: false,
                    supportsDropSchema: true,
                    supportsRenameColumn: true,
                    supportsTriggers: true,
                    supportsTriggerEditing: true,
                    supportsCheckConstraints: true,
                    supportsCheckConstraintEditing: true,
                    supportsRoutines: true,
                    supportsDatabaseTriggerBrowse: true,
                    defaultSSLMode: .preferred,
                    verifiesServerWithSystemTrust: true,
                    supportsPrincipalConnectionLimit: false,
                    supportsRoleLogin: false,
                    largeValueFunctions: .dameng
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "",
                    defaultGroupName: "main",
                    tableEntityName: "Tables",
                    containerEntityName: "Schema",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [],
                    systemDatabaseNames: [],
                    systemSchemaNames: ["SYS", "SYSAUDITOR", "SYSSSO", "CTISYS", "SYSJOB", "SYSGEO2"],
                    fileExtensions: [],
                    databaseGroupingStrategy: .hierarchicalSchema,
                    structureColumnFields: [.name, .type, .nullable, .defaultValue, .autoIncrement, .comment],
                    rowMatchExcludedTypePrefixes: Self.damengRowMatchExcludedTypePrefixes,
                    identifierRules: .dameng
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: damengDialect,
                    statementCompletions: damengCompletions,
                    columnTypesByCategory: damengColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [],
                    category: .relational,
                    tagline: String(localized: "Enterprise relational database for DM8 deployments")
                )
            )),
            ("ClickHouse", PluginMetadataSnapshot(
                displayName: "ClickHouse", iconName: "clickhouse-icon", defaultPort: 8_123,
                requiresAuthentication: true, supportsForeignKeys: false, supportsSchemaEditing: true,
                isDownloadable: true, primaryUrlScheme: "clickhouse", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [
                    ExplainVariant(id: "plan", label: "Plan", sqlPrefix: "EXPLAIN", format: .indentedText),
                    ExplainVariant(
                        id: "pipeline", label: "Pipeline", sqlPrefix: "EXPLAIN PIPELINE", format: .indentedText
                    ),
                    ExplainVariant(id: "ast", label: "AST", sqlPrefix: "EXPLAIN AST", format: .indentedText),
                    ExplainVariant(
                        id: "syntax", label: "Syntax", sqlPrefix: "EXPLAIN SYNTAX", format: .indentedText
                    ),
                    ExplainVariant(
                        id: "estimate", label: "Estimate", sqlPrefix: "EXPLAIN ESTIMATE", format: .indentedText
                    )
                ],
                pathFieldRole: .database,
                supportsHealthMonitor: true, urlSchemes: ["clickhouse", "ch"], postConnectActions: [.selectDatabaseFromLastSession],
                brandColorHex: "#FFD100",
                queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .network, supportsDatabaseSwitching: true,
                structureEditing: SchemaEditingSupport(columnReorder: .alter, foreignKeyEdit: .unsupported),
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: false,
                    statementsCanSwitchDatabase: false,
                    supportsImport: true,
                    supportsExport: true,
                    supportsSSH: true,
                    supportsSSL: true,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: true,
                    supportsQueryProgress: true,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: true,
                    supportsRenameTable: true,
                    supportsRenameView: true,
                    supportsRenameDatabase: true,
                    supportsRoutines: true,
                    supportsOpportunisticTLS: false,
                    tlsImpliedPorts: [8_443, 443],
                    verifiesServerWithSystemTrust: true,
                    requestedTLSVerifiesIdentity: true,
                    readsCheckListsFromDDL: false,
                    readOnlyEnforcement: .engineEnforced
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "main",
                    tableEntityName: "Tables",
                    containerEntityName: "Database",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [],
                    systemDatabaseNames: ["information_schema", "INFORMATION_SCHEMA", "system"],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .byDatabase,
                    structureColumnFields: [.name, .type, .nullable, .defaultValue, .comment],
                    rowMatchTextTypePrefixes: Self.clickhouseRowMatchTextTypePrefixes
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: clickhouseDialect,
                    statementCompletions: [],
                    columnTypesByCategory: clickhouseColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    category: .analytical,
                    tagline: String(localized: "Column-oriented OLAP for big data")
                )
            )),
            ("Beancount", PluginMetadataSnapshot(
                displayName: "Beancount", iconName: "beancount-icon", defaultPort: 0,
                requiresAuthentication: false, supportsForeignKeys: false, supportsSchemaEditing: false,
                isDownloadable: true, primaryUrlScheme: "beancount", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [], pathFieldRole: .filePath,
                supportsHealthMonitor: false, urlSchemes: ["beancount"], postConnectActions: [],
                brandColorHex: "#3F7D20",
                queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .fileBased, supportsDatabaseSwitching: false,
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: false,
                    supportsImport: false,
                    supportsExport: true,
                    supportsSSH: false,
                    supportsSSL: false,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: true,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: false,
                    supportsRenameColumn: false,
                    isEngineReadOnly: true,
                    localFilePathField: .database
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "main",
                    tableEntityName: "Ledger Tables",
                    containerEntityName: "Ledger",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [
                        "id", "transaction_id", "date", "flag", "payee", "narration",
                        "account", "amount", "commodity", "cost_number", "cost_currency",
                        "cost_date", "cost_label", "price_number", "price_currency",
                        "currency", "currencies", "name", "open_date", "path"
                    ],
                    systemDatabaseNames: [],
                    systemSchemaNames: [],
                    fileExtensions: ["beancount"],
                    databaseGroupingStrategy: .flat,
                    structureColumnFields: [.name, .type, .nullable, .defaultValue, .autoIncrement, .comment]
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: SQLDialectDescriptor(
                        identifierQuote: "\"",
                        keywords: [
                            "SELECT", "FROM", "WHERE", "JOIN", "INNER", "LEFT", "RIGHT", "OUTER",
                            "ON", "AND", "OR", "NOT", "IN", "LIKE", "BETWEEN", "AS",
                            "ORDER", "BY", "GROUP", "HAVING", "LIMIT", "OFFSET",
                            "WITH", "RECURSIVE", "UNION", "INTERSECT", "EXCEPT",
                            "CASE", "WHEN", "THEN", "ELSE", "END", "NULL", "IS",
                            "ASC", "DESC", "DISTINCT"
                        ],
                        functions: [
                            "COUNT", "SUM", "AVG", "MAX", "MIN",
                            "COALESCE", "NULLIF", "ROUND", "ABS",
                            "DATE", "STRFTIME", "SUBSTR", "LOWER", "UPPER"
                        ],
                        dataTypes: ["INTEGER", "TEXT", "DATE"],
                        regexSyntax: .unsupported,
                        booleanLiteralStyle: .numeric,
                        likeEscapeStyle: .explicit,
                        paginationStyle: .limit,
                        caseSensitivityStyle: .collationDefined
                    ),
                    statementCompletions: [],
                    columnTypesByCategory: [
                        "Integer": ["INTEGER"],
                        "String": ["TEXT"],
                        "Date": ["DATE"]
                    ]
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [
                        ConnectionField(
                            id: "beancountRunLedgerPlugins",
                            label: String(localized: "Run Ledger Plugins"),
                            defaultValue: "false",
                            fieldType: .toggle,
                            section: .advanced
                        )
                    ],
                    category: .analytical,
                    tagline: String(localized: "Plain-text accounting ledgers")
                )
            )),
            ("Cassandra", PluginMetadataSnapshot(
                displayName: "Cassandra / ScyllaDB", iconName: "cassandra-icon", defaultPort: 9_042,
                requiresAuthentication: false, supportsForeignKeys: false, supportsSchemaEditing: true,
                isDownloadable: true, primaryUrlScheme: "cassandra", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [], pathFieldRole: .database,
                supportsHealthMonitor: true, urlSchemes: ["cassandra", "cql", "scylladb", "scylla"],
                postConnectActions: [],
                brandColorHex: "#26A0D8",
                queryLanguageName: "CQL", editorLanguage: .sql,
                connectionMode: .network, supportsDatabaseSwitching: true,
                structureEditing: SchemaEditingSupport(structureEdits: .cassandra),
                capabilities: cassandraCapabilities,
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "default",
                    tableEntityName: "Tables",
                    containerEntityName: "Keyspace",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [],
                    systemDatabaseNames: [
                        "system", "system_schema", "system_auth", "system_distributed", "system_traces",
                        "system_virtual_schema", "system_distributed_everywhere", "system_views", "system_replicated_keys"
                    ],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .byDatabase,
                    structureColumnFields: [.name, .type]
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: cassandraDialect,
                    statementCompletions: [],
                    columnTypesByCategory: cassandraColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: AWSAuthFields.standard() + cassandraConsistencyFields(),
                    category: .wideColumn,
                    tagline: String(localized: "Distributed wide-column store")
                )
            )),
            ("ScyllaDB", PluginMetadataSnapshot(
                displayName: "ScyllaDB", iconName: "scylladb-icon", defaultPort: 9_042,
                requiresAuthentication: false, supportsForeignKeys: false, supportsSchemaEditing: true,
                isDownloadable: true, primaryUrlScheme: "scylladb", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [], pathFieldRole: .database,
                supportsHealthMonitor: true, urlSchemes: ["scylladb", "scylla"],
                postConnectActions: [],
                brandColorHex: "#6B2EE3",
                queryLanguageName: "CQL", editorLanguage: .sql,
                connectionMode: .network, supportsDatabaseSwitching: true,
                structureEditing: SchemaEditingSupport(structureEdits: .cassandra),
                capabilities: cassandraCapabilities,
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "default",
                    tableEntityName: "Tables",
                    containerEntityName: "Keyspace",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [],
                    systemDatabaseNames: [
                        "system", "system_schema", "system_auth", "system_distributed", "system_distributed_everywhere",
                        "system_traces", "system_views", "system_virtual_schema", "system_replicated_keys"
                    ],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .byDatabase,
                    structureColumnFields: [.name, .type]
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: cassandraDialect,
                    statementCompletions: [],
                    columnTypesByCategory: cassandraColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [
                        ConnectionField(
                            id: "sslCaCertPath",
                            label: "CA Certificate",
                            placeholder: "/path/to/ca-cert.pem",
                            section: .advanced
                        )
                    ] + cassandraConsistencyFields(),
                    category: .wideColumn,
                    tagline: String(localized: "C++ rewrite of Cassandra, faster")
                )
            )),
            ("etcd", PluginMetadataSnapshot(
                displayName: "etcd", iconName: "etcd-icon", defaultPort: 2_379,
                requiresAuthentication: false, supportsForeignKeys: false, supportsSchemaEditing: false,
                isDownloadable: true, primaryUrlScheme: "etcd", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [], pathFieldRole: .database,
                supportsHealthMonitor: true, urlSchemes: ["etcd", "etcds"], postConnectActions: [],
                brandColorHex: "#419EDA",
                queryLanguageName: "etcdctl", editorLanguage: .bash,
                connectionMode: .network, supportsDatabaseSwitching: false,
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: false,
                    supportsImport: false,
                    supportsExport: true,
                    supportsSSH: true,
                    supportsSSL: false,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: false,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: false,
                    supportsOpportunisticTLS: false,
                    supportsColumnSort: false,
                    supportsRawFilter: false,
                    dataCommands: Self.etcdDataCommands
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "main",
                    tableEntityName: "Keys",
                    containerEntityName: "Database",
                    defaultPrimaryKeyColumn: "Key",
                    immutableColumns: [],
                    systemDatabaseNames: [],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .flat,
                    structureColumnFields: [.name, .type, .nullable]
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: nil,
                    statementCompletions: etcdCompletions,
                    columnTypesByCategory: ["String": ["string"]]
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [
                        ConnectionField(
                            id: "etcdKeyPrefix",
                            label: String(localized: "Key Prefix Root"),
                            placeholder: "/",
                            section: .advanced
                        ),
                        ConnectionField(
                            id: "etcdTlsMode",
                            label: String(localized: "TLS Mode"),
                            defaultValue: "Disabled",
                            fieldType: .dropdown(options: [
                                .init(value: "Disabled", label: String(localized: "Disabled")),
                                .init(value: "Required", label: String(localized: "Required (skip verify)")),
                                .init(value: "VerifyCA", label: String(localized: "Verify CA")),
                                .init(value: "VerifyIdentity", label: String(localized: "Verify Identity")),
                            ]),
                            section: .advanced
                        ),
                        ConnectionField(
                            id: "etcdCaCertPath",
                            label: String(localized: "CA Certificate"),
                            placeholder: "/path/to/ca.pem",
                            section: .advanced
                        ),
                        ConnectionField(
                            id: "etcdClientCertPath",
                            label: String(localized: "Client Certificate"),
                            placeholder: "/path/to/client.pem",
                            section: .advanced
                        ),
                        ConnectionField(
                            id: "etcdClientKeyPath",
                            label: String(localized: "Client Key"),
                            placeholder: "/path/to/client-key.pem",
                            section: .advanced
                        ),
                    ],
                    category: .coordination,
                    tagline: String(localized: "Distributed key-value store for service discovery"),
                    hidesBuiltInDatabase: true
                )
            )),
            ("Cloudflare D1", PluginMetadataSnapshot(
                displayName: "Cloudflare D1", iconName: "cloudflare-d1-icon", defaultPort: 0,
                requiresAuthentication: true, supportsForeignKeys: true, supportsSchemaEditing: true,
                isDownloadable: true, primaryUrlScheme: "d1", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [
                    ExplainVariant(
                        id: "plan", label: "Query Plan", sqlPrefix: "EXPLAIN QUERY PLAN", format: .sqliteQueryPlan
                    )
                ],
                pathFieldRole: .database,
                supportsHealthMonitor: true, urlSchemes: ["d1"], postConnectActions: [],
                brandColorHex: "#F6821F",
                queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .apiOnly, supportsDatabaseSwitching: true,
                structureEditing: SchemaEditingSupport(columnReorder: .rebuild, foreignKeyEdit: .rebuild),
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: false,
                    statementsCanSwitchDatabase: false,
                    supportsImport: false,
                    supportsExport: true,
                    supportsSSH: false,
                    supportsSSL: false,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: false,
                    supportsReadOnlyMode: true,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: true,
                    supportsRenameTable: true,
                    supportsTriggers: true,
                    supportsTriggerEditing: true,
                    supportsDatabaseTriggerBrowse: true,
                    exactRowCountIsFullScan: true
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "main",
                    tableEntityName: "Tables",
                    containerEntityName: "Database",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [],
                    systemDatabaseNames: [],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .flat,
                    structureColumnFields: [.name, .type, .nullable, .defaultValue]
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: cloudflareD1Dialect,
                    statementCompletions: [],
                    columnTypesByCategory: d1ColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [
                        ConnectionField(
                            id: "cfAccountId",
                            label: String(localized: "Account ID"),
                            placeholder: "Cloudflare Account ID",
                            required: true,
                            section: .authentication
                        )
                    ],
                    category: .cloud,
                    tagline: String(localized: "Serverless SQLite at the edge")
                )
            )),
            ("libSQL", PluginMetadataSnapshot(
                displayName: "libSQL / Turso", iconName: "libsql-icon", defaultPort: 0,
                requiresAuthentication: false, supportsForeignKeys: true, supportsSchemaEditing: true,
                isDownloadable: true, primaryUrlScheme: "libsql", parameterStyle: .questionMark,
                navigationModel: .standard, explainVariants: [
                    ExplainVariant(
                        id: "plan", label: "Query Plan", sqlPrefix: "EXPLAIN QUERY PLAN", format: .sqliteQueryPlan
                    )
                ],
                pathFieldRole: .database,
                supportsHealthMonitor: true, urlSchemes: ["libsql"], postConnectActions: [],
                brandColorHex: "#4FF8D2",
                queryLanguageName: "SQL", editorLanguage: .sql,
                connectionMode: .apiOnly, supportsDatabaseSwitching: false,
                structureEditing: SchemaEditingSupport(columnReorder: .rebuild, foreignKeyEdit: .rebuild),
                capabilities: PluginMetadataSnapshot.CapabilityFlags(
                    supportsSchemaSwitching: false,
                    supportsImport: false,
                    supportsExport: true,
                    supportsSSH: false,
                    supportsSSL: false,
                    supportsCascadeDrop: false,
                    supportsForeignKeyDisable: true,
                    supportsReadOnlyMode: true,
                    supportsQueryProgress: false,
                    requiresReconnectForDatabaseSwitch: false,
                    supportsDropDatabase: false,
                    supportsRenameTable: true,
                    supportsTriggers: true,
                    supportsTriggerEditing: true,
                    supportsDatabaseTriggerBrowse: true,
                    localFilePathField: .additionalField("libsqlFilePath"),
                    newDatabaseFileExtensions: Self.sqliteFileExtensions
                ),
                schema: PluginMetadataSnapshot.SchemaInfo(
                    defaultSchemaName: "public",
                    defaultGroupName: "main",
                    tableEntityName: "Tables",
                    containerEntityName: "Database",
                    defaultPrimaryKeyColumn: nil,
                    immutableColumns: [],
                    systemDatabaseNames: [],
                    systemSchemaNames: [],
                    fileExtensions: [],
                    databaseGroupingStrategy: .flat,
                    structureColumnFields: [.name, .type, .nullable, .defaultValue]
                ),
                editor: PluginMetadataSnapshot.EditorConfig(
                    sqlDialect: d1Dialect,
                    statementCompletions: [],
                    columnTypesByCategory: d1ColumnTypes
                ),
                connection: PluginMetadataSnapshot.ConnectionConfig(
                    additionalConnectionFields: [
                        ConnectionField(
                            id: "libsqlMode",
                            label: String(localized: "Connection Mode"),
                            defaultValue: "remote",
                            fieldType: .dropdown(options: [
                                ConnectionField.DropdownOption(
                                    value: "remote",
                                    label: String(localized: "Remote (Turso)")
                                ),
                                ConnectionField.DropdownOption(
                                    value: "local",
                                    label: String(localized: "Local File")
                                )
                            ]),
                            section: .authentication,
                            hidesPassword: true
                        ),
                        ConnectionField(
                            id: "databaseUrl",
                            label: String(localized: "Database URL"),
                            placeholder: "https://your-db.turso.io",
                            required: true,
                            section: .authentication,
                            visibleWhen: FieldVisibilityRule(fieldId: "libsqlMode", values: ["remote"])
                        ),
                        ConnectionField(
                            id: "libsqlFilePath",
                            label: String(localized: "Database File"),
                            placeholder: "/path/to/database.db",
                            required: true,
                            section: .authentication,
                            visibleWhen: FieldVisibilityRule(fieldId: "libsqlMode", values: ["local"])
                        ),
                        .attachedDatabases(visibleWhen: FieldVisibilityRule(fieldId: "libsqlMode", values: ["local"])),
                        .loadableExtensions(visibleWhen: FieldVisibilityRule(fieldId: "libsqlMode", values: ["local"]))
                    ],
                    category: .cloud,
                    tagline: String(localized: "Distributed SQLite by Turso")
                )
            )),
        ] + tursoPluginDefaults(dialect: d1Dialect, columnTypes: d1ColumnTypes)
            + duckdbPluginDefaults(dialect: duckdbDialect, columnTypes: duckdbColumnTypes)
            + cloudPluginDefaults() + elasticsearchPluginDefaults() + surrealDBPluginDefaults()
            + kafkaPluginDefaults() + typesensePluginDefaults() + r2SQLPluginDefaults()
            + weaviatePluginDefaults() + hanaPluginDefaults() + firebasePluginDefaults() + bigtablePluginDefaults()
            + neo4jPluginDefaults()
            + trinoPluginDefaults() + memcachedPluginDefaults() + qdrantPluginDefaults() + influxDBPluginDefaults()
    }
    // swiftlint:enable function_body_length
}

private extension SQLDialectDescriptor {
    func withLikePatternByteLimit(_ limit: Int) -> SQLDialectDescriptor {
        SQLDialectDescriptor(
            identifierQuote: identifierQuote,
            keywords: keywords,
            functions: functions,
            dataTypes: dataTypes,
            tableOptions: tableOptions,
            regexSyntax: regexSyntax,
            booleanLiteralStyle: booleanLiteralStyle,
            likeEscapeStyle: likeEscapeStyle,
            paginationStyle: paginationStyle,
            offsetFetchOrderBy: offsetFetchOrderBy,
            requiresBackslashEscaping: requiresBackslashEscaping,
            autoLimitStyle: autoLimitStyle,
            caseSensitivityStyle: caseSensitivityStyle,
            caseFoldFunction: caseFoldFunction,
            operators: operators,
            textCastTypeName: textCastTypeName,
            functionNamesAreCaseInsensitive: functionNamesAreCaseInsensitive,
            lexicalFeatures: lexicalFeatures,
            typeNamesAreCaseInsensitive: typeNamesAreCaseInsensitive,
            likePatternByteLimit: limit
        )
    }
}

// Kept identical to CassandraConsistency.connectionFields in the plugin. ScyllaDB's form shows this list even once the
// plugin is loaded (registerVariant).
private func cassandraConsistencyFields() -> [ConnectionField] {
    let levels = ["LOCAL_ONE", "ONE", "TWO", "THREE", "QUORUM", "LOCAL_QUORUM", "EACH_QUORUM", "ALL", "ANY"]
    let serialLevels = ["SERIAL", "LOCAL_SERIAL"]
    let unset = ConnectionField.DropdownOption(value: "", label: String(localized: "Default"))
    return [
        ConnectionField(
            id: "cassandraConsistency",
            label: String(localized: "Consistency"),
            fieldType: .dropdown(options: [unset] + levels.map { .init(value: $0, label: $0) }),
            section: .advanced
        ),
        ConnectionField(
            id: "cassandraSerialConsistency",
            label: String(localized: "Serial Consistency"),
            fieldType: .dropdown(options: [unset] + serialLevels.map { .init(value: $0, label: $0) }),
            section: .advanced
        ),
    ]
}
