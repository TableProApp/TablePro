// swift-tools-version: 6.0

import PackageDescription

// The plugins and the iOS app compile this code under SWIFT_APPROACHABLE_CONCURRENCY and MemberImportVisibility.
let pluginCoreSettings: [SwiftSetting] = [
    .enableUpcomingFeature("NonisolatedNonsendingByDefault"),
    .enableUpcomingFeature("InferIsolatedConformances"),
    .enableUpcomingFeature("MemberImportVisibility")
]

let package = Package(
    name: "TableProCore",
    platforms: [
        .macOS(.v13),
        .iOS(.v17)
    ],
    products: [
        .library(name: "TableProCoreTypes", targets: ["TableProCoreTypes"]),
        .library(name: "TableProGeometry", targets: ["TableProGeometry"]),
        .library(name: "TableProTheme", targets: ["TableProTheme"]),
        .library(name: "TableProPluginKit", targets: ["TableProPluginKit"]),
        .library(name: "TableProModels", targets: ["TableProModels"]),
        .library(name: "TableProImport", targets: ["TableProImport"]),
        .library(name: "TableProDatabase", targets: ["TableProDatabase"]),
        .library(name: "TableProQuery", targets: ["TableProQuery"]),
        .library(name: "TableProSyncTransport", targets: ["TableProSyncTransport"]),
        .library(name: "TableProUIModels", targets: ["TableProUIModels"]),
        .library(name: "TableProSync", targets: ["TableProSync"]),
        .library(name: "TableProMSSQLCore", targets: ["TableProMSSQLCore"]),
        .library(name: "TableProKerberos", targets: ["TableProKerberos"]),
        .library(name: "TableProTeradataCore", targets: ["TableProTeradataCore"]),
        .library(name: "TableProTrinoCore", targets: ["TableProTrinoCore"]),
        .library(name: "TableProDamengCore", targets: ["TableProDamengCore"]),
        .library(name: "TableProTLSClientIdentity", targets: ["TableProTLSClientIdentity"]),
        .library(name: "TableProTLSTestFixtures", targets: ["TableProTLSTestFixtures"]),
        .library(name: "TableProGoogleCloud", targets: ["TableProGoogleCloud"]),
        .library(name: "TableProSpannerCore", targets: ["TableProSpannerCore"]),
        .library(name: "TableProWeaviateCore", targets: ["TableProWeaviateCore"]),
        .library(name: "TableProWeaviateClient", targets: ["TableProWeaviateClient"]),
        .library(name: "TableProQdrantCore", targets: ["TableProQdrantCore"]),
        .library(name: "TableProQdrantClient", targets: ["TableProQdrantClient"]),
        .library(name: "TableProInfluxDBCore", targets: ["TableProInfluxDBCore"]),
        .library(name: "TableProNeo4jCore", targets: ["TableProNeo4jCore"]),
        .library(name: "TableProFirebaseCore", targets: ["TableProFirebaseCore"]),
        .library(name: "TableProFirebaseClient", targets: ["TableProFirebaseClient"]),
        .library(name: "TableProBigtableCore", targets: ["TableProBigtableCore"]),
        .library(name: "TableProNumberFormatting", targets: ["TableProNumberFormatting"]),
        .library(name: "TableProDocumentPath", targets: ["TableProDocumentPath"]),
        .library(name: "TableProJavaScriptText", targets: ["TableProJavaScriptText"]),
        .library(name: "TableProLogRedaction", targets: ["TableProLogRedaction"]),
        .library(name: "TableProR2SQLCore", targets: ["TableProR2SQLCore"]),
        .library(name: "TableProConnectionLibrary", targets: ["TableProConnectionLibrary"]),
        .library(name: "TableProSQLGrammar", targets: ["TableProSQLGrammar"]),
        .library(name: "TableProSQLFile", targets: ["TableProSQLFile"]),
        .library(name: "TableProSQLQuoting", targets: ["TableProSQLQuoting"]),
        .library(name: "TableProProcess", targets: ["TableProProcess"]),
        .library(name: "TableProSQLVocabulary", targets: ["TableProSQLVocabulary"]),
        .library(name: "TableProAutocomplete", targets: ["TableProAutocomplete"]),
        .library(name: "TableProSSHTransport", targets: ["TableProSSHTransport"]),
        .library(name: "CSQLite", targets: ["CSQLite"]),
        .library(name: "TableProSQLiteCore", targets: ["TableProSQLiteCore"]),
        .library(name: "TableProTabularIO", targets: ["TableProTabularIO"]),
        .library(name: "TableProTabular", targets: ["TableProTabular"]),
        .library(name: "TableProMySQLCore", targets: ["TableProMySQLCore"]),
        .library(name: "TableProPostgreSQLCore", targets: ["TableProPostgreSQLCore"]),
        .library(name: "TableProRedisCore", targets: ["TableProRedisCore"]),
        .library(name: "TableProMemcachedCore", targets: ["TableProMemcachedCore"]),
        .library(name: "TableProHTTP", targets: ["TableProHTTP"]),
        .library(name: "TableProSnowflakeCore", targets: ["TableProSnowflakeCore"]),
        .library(name: "TableProTestSupport", targets: ["TableProTestSupport"]),
        .library(name: "TableProWireIO", targets: ["TableProWireIO"]),
        .library(name: "TableProGzip", targets: ["TableProGzip"]),
        .library(name: "TableProKafkaCore", targets: ["TableProKafkaCore"]),
        .library(name: "TableProCassandraCore", targets: ["TableProCassandraCore"]),
        .library(name: "TableProEtcdCore", targets: ["TableProEtcdCore"]),
        .library(name: "TableProElasticsearchCore", targets: ["TableProElasticsearchCore"]),
        .library(name: "TableProDuckDBCore", targets: ["TableProDuckDBCore"])
    ],
    // Kafka brokers hand back whatever codec the producer stored, and macOS has no zstd.
    dependencies: [
        .package(url: "https://github.com/facebook/zstd", from: "1.5.0")
    ],
    targets: [
        .target(
            name: "TableProNumberFormatting",
            dependencies: [],
            path: "Sources/TableProNumberFormatting"
        ),
        .target(
            name: "TableProDocumentPath",
            dependencies: [],
            path: "Sources/TableProDocumentPath"
        ),
        .target(
            name: "TableProJavaScriptText",
            dependencies: [],
            path: "Sources/TableProJavaScriptText"
        ),
        .target(
            name: "TableProLogRedaction",
            dependencies: [],
            path: "Sources/TableProLogRedaction"
        ),
        .target(
            name: "TableProCoreTypes",
            dependencies: [],
            path: "Sources/TableProCoreTypes"
        ),
        .target(
            name: "TableProGeometry",
            dependencies: [],
            path: "Sources/TableProGeometry"
        ),
        .target(
            name: "TableProTheme",
            dependencies: [],
            path: "Sources/TableProTheme"
        ),
        .target(
            name: "TableProPluginKit",
            dependencies: [],
            path: "Sources/TableProPluginKit"
        ),
        .target(
            name: "TableProModels",
            dependencies: ["TableProPluginKit", "TableProCoreTypes", "TableProSSHTransport"],
            path: "Sources/TableProModels"
        ),
        .target(
            name: "TableProImport",
            dependencies: ["TableProConnectionLibrary", "TableProCoreTypes", "TableProSSHTransport"],
            path: "Sources/TableProImport"
        ),
        .target(
            name: "TableProDatabase",
            dependencies: ["TableProModels", "TableProCoreTypes", "TableProPluginKit", "TableProSQLGrammar", "TableProSQLQuoting", "TableProSSHTransport"],
            path: "Sources/TableProDatabase"
        ),
        .target(
            name: "TableProQuery",
            dependencies: [
                "TableProModels", "TableProPluginKit", "TableProCoreTypes", "TableProSQLGrammar", "TableProSQLQuoting",
                "TableProRedisCore"
            ],
            path: "Sources/TableProQuery"
        ),
        .target(
            name: "TableProSyncTransport",
            dependencies: [],
            path: "Sources/TableProSyncTransport"
        ),
        .target(
            name: "TableProUIModels",
            dependencies: [],
            path: "Sources/TableProUIModels"
        ),
        .target(
            name: "TableProSync",
            dependencies: ["TableProSyncTransport", "TableProModels", "TableProCoreTypes", "TableProConnectionLibrary"],
            path: "Sources/TableProSync"
        ),
        .target(
            name: "TableProMSSQLCore",
            dependencies: ["TableProCoreTypes", "TableProSQLGrammar", "TableProSQLQuoting"],
            path: "Sources/TableProMSSQLCore"
        ),
        .target(
            name: "TableProKerberos",
            dependencies: ["TableProCoreTypes"],
            path: "Sources/TableProKerberos"
        ),
        .target(
            name: "TableProTeradataCore",
            dependencies: ["TableProSQLQuoting", "TableProWireIO"],
            path: "Sources/TableProTeradataCore"
        ),
        .target(
            name: "TableProTrinoCore",
            dependencies: ["TableProSQLGrammar", "TableProSQLQuoting", "TableProTLSClientIdentity", "TableProHTTP"],
            path: "Sources/TableProTrinoCore"
        ),
        .target(
            name: "TableProDamengCore",
            dependencies: ["TableProSQLGrammar"],
            path: "Sources/TableProDamengCore",
            swiftSettings: pluginCoreSettings
        ),
        .target(
            name: "TableProTLSClientIdentity",
            dependencies: [],
            path: "Sources/TableProTLSClientIdentity"
        ),
        .target(
            name: "TableProTLSTestFixtures",
            dependencies: [],
            path: "Tests/TableProTLSTestFixtures"
        ),
        .target(
            name: "TableProTestSupport",
            dependencies: [],
            path: "Tests/TableProTestSupport"
        ),
        .target(
            name: "TableProGoogleCloud",
            dependencies: ["TableProHTTP", "TableProSQLQuoting", "TableProWireIO"],
            path: "Sources/TableProGoogleCloud"
        ),
        .target(
            name: "TableProSpannerCore",
            dependencies: ["TableProGoogleCloud", "TableProSQLQuoting"],
            path: "Sources/TableProSpannerCore"
        ),
        .target(
            name: "TableProWeaviateCore",
            dependencies: [],
            path: "Sources/TableProWeaviateCore"
        ),
        // Only the plugin links this; the app tiers statements with TableProWeaviateCore alone.
        .target(
            name: "TableProWeaviateClient",
            dependencies: ["TableProWeaviateCore"],
            path: "Sources/TableProWeaviateClient"
        ),
        .target(
            name: "TableProQdrantCore",
            dependencies: [],
            path: "Sources/TableProQdrantCore",
            swiftSettings: pluginCoreSettings
        ),
        // Only the plugin links this; the app tiers statements with TableProQdrantCore alone.
        .target(
            name: "TableProQdrantClient",
            dependencies: ["TableProQdrantCore", "TableProWireIO"],
            path: "Sources/TableProQdrantClient",
            swiftSettings: pluginCoreSettings
        ),
        .target(
            name: "TableProInfluxDBCore",
            dependencies: ["TableProWireIO"],
            path: "Sources/TableProInfluxDBCore"
        ),
        .target(
            name: "TableProNeo4jCore",
            dependencies: ["TableProSQLQuoting"],
            path: "Sources/TableProNeo4jCore"
        ),
        .target(
            name: "TableProBigtableCore",
            dependencies: ["TableProGoogleCloud"],
            path: "Sources/TableProBigtableCore"
        ),
        .target(
            name: "TableProFirebaseCore",
            dependencies: [],
            path: "Sources/TableProFirebaseCore"
        ),
        // Only the plugin links this; the app tiers statements with TableProFirebaseCore alone.
        .target(
            name: "TableProFirebaseClient",
            dependencies: ["TableProFirebaseCore", "TableProGoogleCloud", "TableProWireIO"],
            path: "Sources/TableProFirebaseClient"
        ),
        .target(
            name: "TableProR2SQLCore",
            dependencies: ["TableProHTTP", "TableProSQLQuoting", "TableProWireIO"],
            path: "Sources/TableProR2SQLCore"
        ),
        .target(
            name: "TableProConnectionLibrary",
            dependencies: ["TableProDuckDBCore"],
            path: "Sources/TableProConnectionLibrary"
        ),
        .target(
            name: "TableProSQLGrammar",
            dependencies: ["TableProSQLQuoting"],
            path: "Sources/TableProSQLGrammar"
        ),
        // Reads a .sql file for both apps' imports, so never TableProPluginKit.
        .target(
            name: "TableProSQLFile",
            dependencies: ["TableProSQLGrammar", "TableProTabularIO", "TableProGzip"],
            path: "Sources/TableProSQLFile",
            swiftSettings: pluginCoreSettings
        ),
        // Linked by PluginKit, plugin bundles and both apps, so it depends on nothing.
        .target(
            name: "TableProSQLQuoting",
            dependencies: [],
            path: "Sources/TableProSQLQuoting"
        ),
        // Starts every child process outside PluginKit and reads and writes its descriptors. Foundation only, with the
        // descriptor code behind canImport(Darwin), so it builds on Linux too.
        .target(
            name: "TableProProcess",
            dependencies: [],
            path: "Sources/TableProProcess"
        ),
        // Linked by the macOS app, six plugin bundles and the iOS app, so never TableProPluginKit.
        .target(
            name: "TableProSQLVocabulary",
            dependencies: [],
            path: "Sources/TableProSQLVocabulary",
            swiftSettings: pluginCoreSettings
        ),
        // The macOS app links it, so never TableProPluginKit.
        .target(
            name: "TableProAutocomplete",
            dependencies: ["TableProSQLGrammar", "TableProSQLQuoting", "TableProSQLVocabulary"],
            path: "Sources/TableProAutocomplete",
            swiftSettings: pluginCoreSettings
        ),
        .target(
            name: "TableProSSHTransport",
            dependencies: [],
            path: "Sources/TableProSSHTransport"
        ),
        .target(
            name: "CSQLite",
            dependencies: [],
            path: "Sources/CSQLite"
        ),
        .target(
            name: "TableProTabularIO",
            dependencies: ["TableProWireIO"],
            path: "Sources/TableProTabularIO"
        ),
        .target(
            name: "TableProTabular",
            dependencies: ["TableProTabularIO", "TableProNumberFormatting"],
            path: "Sources/TableProTabular"
        ),
        // CSQLite carries the headers only. The plugins and the iOS app link the vendored SQLite.
        .target(
            name: "TableProSQLiteCore",
            dependencies: ["CSQLite"],
            path: "Sources/TableProSQLiteCore"
        ),
        // Linked by a plugin bundle, so never TableProPluginKit: the plugin would carry its own copy of PluginKit's types.
        .target(
            name: "TableProMySQLCore",
            dependencies: ["TableProGeometry", "TableProSQLQuoting"],
            path: "Sources/TableProMySQLCore",
            swiftSettings: pluginCoreSettings
        ),
        .target(
            name: "TableProPostgreSQLCore",
            dependencies: ["TableProSQLQuoting"],
            path: "Sources/TableProPostgreSQLCore",
            swiftSettings: pluginCoreSettings
        ),
        // Linked by a plugin bundle, so never TableProPluginKit.
        .target(
            name: "TableProElasticsearchCore",
            dependencies: ["TableProWireIO"],
            path: "Sources/TableProElasticsearchCore",
            swiftSettings: pluginCoreSettings
        ),
        .target(
            name: "TableProMemcachedCore",
            dependencies: [],
            path: "Sources/TableProMemcachedCore",
            swiftSettings: pluginCoreSettings
        ),
        .target(
            name: "TableProRedisCore",
            dependencies: [],
            path: "Sources/TableProRedisCore",
            swiftSettings: pluginCoreSettings
        ),
        // Linked by the macOS app, a plugin bundle and the iOS app, so never TableProPluginKit.
        .target(
            name: "TableProHTTP",
            dependencies: ["TableProWireIO"],
            path: "Sources/TableProHTTP",
            swiftSettings: pluginCoreSettings
        ),
        // Linked by a plugin bundle, so never TableProPluginKit.
        .target(
            name: "TableProSnowflakeCore",
            dependencies: ["TableProHTTP"],
            path: "Sources/TableProSnowflakeCore",
            swiftSettings: pluginCoreSettings
        ),
        .target(
            name: "TableProWireIO",
            dependencies: [],
            path: "Sources/TableProWireIO"
        ),
        .target(
            name: "TableProGzip",
            dependencies: ["TableProWireIO"],
            path: "Sources/TableProGzip"
        ),
        // Linked by a plugin bundle, so never TableProPluginKit.
        .target(
            name: "TableProKafkaCore",
            dependencies: [
                "TableProWireIO",
                "TableProGzip",
                .product(name: "libzstd", package: "zstd")
            ],
            path: "Sources/TableProKafkaCore",
            swiftSettings: pluginCoreSettings
        ),
        .target(
            name: "TableProCassandraCore",
            dependencies: ["TableProSQLGrammar", "TableProSQLQuoting"],
            path: "Sources/TableProCassandraCore",
            swiftSettings: pluginCoreSettings
        ),
        // Linked by the macOS app and a plugin bundle, so never TableProPluginKit.
        .target(
            name: "TableProEtcdCore",
            dependencies: [],
            path: "Sources/TableProEtcdCore",
            swiftSettings: pluginCoreSettings
        ),
        // Linked by a plugin bundle, so never TableProPluginKit.
        .target(
            name: "TableProDuckDBCore",
            dependencies: ["TableProSQLGrammar", "TableProSQLQuoting"],
            path: "Sources/TableProDuckDBCore",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProBigtableCoreTests",
            dependencies: ["TableProBigtableCore", "TableProGoogleCloud", "TableProWireIO"],
            path: "Tests/TableProBigtableCoreTests"
        ),
        .testTarget(
            name: "TableProNeo4jCoreTests",
            dependencies: ["TableProNeo4jCore"],
            path: "Tests/TableProNeo4jCoreTests"
        ),
        .testTarget(
            name: "TableProWeaviateClientTests",
            dependencies: ["TableProWeaviateClient", "TableProWeaviateCore", "TableProTLSTestFixtures"],
            path: "Tests/TableProWeaviateClientTests"
        ),
        .testTarget(
            name: "TableProFirebaseCoreTests",
            dependencies: ["TableProFirebaseCore", "TableProFirebaseClient", "TableProGoogleCloud", "TableProWireIO"],
            path: "Tests/TableProFirebaseCoreTests"
        ),
        .testTarget(
            name: "TableProR2SQLCoreTests",
            dependencies: ["TableProR2SQLCore", "TableProWireIO"],
            path: "Tests/TableProR2SQLCoreTests"
        ),
        .testTarget(
            name: "TableProSpannerCoreTests",
            dependencies: ["TableProSpannerCore"],
            path: "Tests/TableProSpannerCoreTests"
        ),
        .testTarget(
            name: "TableProTeradataCoreTests",
            dependencies: ["TableProTeradataCore", "TableProWireIO"],
            path: "Tests/TableProTeradataCoreTests"
        ),
        .testTarget(
            name: "TableProQdrantCoreTests",
            dependencies: ["TableProQdrantCore", "TableProQdrantClient", "TableProWireIO"],
            path: "Tests/TableProQdrantCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProInfluxDBCoreTests",
            dependencies: ["TableProInfluxDBCore"],
            path: "Tests/TableProInfluxDBCoreTests"
        ),
        .testTarget(
            name: "TableProTrinoCoreTests",
            dependencies: ["TableProTrinoCore", "TableProSQLGrammar", "TableProTLSTestFixtures"],
            path: "Tests/TableProTrinoCoreTests"
        ),
        .testTarget(
            name: "TableProDamengCoreTests",
            dependencies: ["TableProDamengCore", "TableProSQLGrammar"],
            path: "Tests/TableProDamengCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProTabularIOTests",
            dependencies: ["TableProTabularIO", "TableProPluginKit"],
            path: "Tests/TableProTabularIOTests"
        ),
        .testTarget(
            name: "TableProTabularTests",
            dependencies: ["TableProTabular", "TableProTabularIO", "TableProNumberFormatting"],
            path: "Tests/TableProTabularTests"
        ),
        .testTarget(
            name: "TableProConnectionLibraryTests",
            dependencies: ["TableProConnectionLibrary"],
            path: "Tests/TableProConnectionLibraryTests"
        ),
        .testTarget(
            name: "TableProCoreTypesTests",
            dependencies: ["TableProCoreTypes", "TableProTestSupport"],
            path: "Tests/TableProCoreTypesTests"
        ),
        .testTarget(
            name: "TableProSSHTransportTests",
            dependencies: ["TableProSSHTransport", "TableProTestSupport"],
            path: "Tests/TableProSSHTransportTests"
        ),
        .testTarget(
            name: "TableProGeometryTests",
            dependencies: ["TableProGeometry"],
            path: "Tests/TableProGeometryTests"
        ),
        .testTarget(
            name: "TableProThemeTests",
            dependencies: ["TableProTheme"],
            path: "Tests/TableProThemeTests"
        ),
        .testTarget(
            name: "TableProUIModelsTests",
            dependencies: ["TableProUIModels"],
            path: "Tests/TableProUIModelsTests"
        ),
        .testTarget(
            name: "TableProNumberFormattingTests",
            dependencies: ["TableProNumberFormatting"],
            path: "Tests/TableProNumberFormattingTests"
        ),
        .testTarget(
            name: "TableProJavaScriptTextTests",
            dependencies: ["TableProJavaScriptText"],
            path: "Tests/TableProJavaScriptTextTests"
        ),
        .testTarget(
            name: "TableProLogRedactionTests",
            dependencies: ["TableProLogRedaction"],
            path: "Tests/TableProLogRedactionTests"
        ),
        .testTarget(
            name: "TableProModelsTests",
            dependencies: ["TableProModels", "TableProPluginKit", "TableProSSHTransport"],
            path: "Tests/TableProModelsTests"
        ),
        .testTarget(
            name: "TableProImportTests",
            dependencies: ["TableProImport"],
            path: "Tests/TableProImportTests"
        ),
        .testTarget(
            name: "TableProDatabaseTests",
            dependencies: ["TableProDatabase", "TableProModels", "TableProPluginKit", "TableProSSHTransport", "TableProTestSupport"],
            path: "Tests/TableProDatabaseTests"
        ),
        .testTarget(
            name: "TableProQueryTests",
            dependencies: ["TableProQuery", "TableProModels", "TableProPluginKit"],
            path: "Tests/TableProQueryTests"
        ),
        .testTarget(
            name: "TableProSQLGrammarTests",
            dependencies: ["TableProSQLGrammar"],
            path: "Tests/TableProSQLGrammarTests"
        ),
        .testTarget(
            name: "TableProSQLFileTests",
            dependencies: ["TableProSQLFile", "TableProSQLGrammar", "TableProTabularIO", "TableProGzip"],
            path: "Tests/TableProSQLFileTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProSQLQuotingTests",
            dependencies: ["TableProSQLQuoting", "TableProSQLGrammar", "CSQLite"],
            path: "Tests/TableProSQLQuotingTests",
            // CSQLite carries the headers only; the apps link the vendored library. The test reads quoted text
            // back through SQLite's own tokenizer, which the system library shares.
            linkerSettings: [.linkedLibrary("sqlite3")]
        ),
        .testTarget(
            name: "TableProProcessTests",
            dependencies: ["TableProProcess", "TableProTestSupport"],
            path: "Tests/TableProProcessTests"
        ),
        .testTarget(
            name: "TableProSQLVocabularyTests",
            dependencies: ["TableProSQLVocabulary", "TableProPluginKit"],
            path: "Tests/TableProSQLVocabularyTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProAutocompleteTests",
            dependencies: ["TableProAutocomplete", "TableProSQLGrammar"],
            path: "Tests/TableProAutocompleteTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProMSSQLCoreTests",
            dependencies: ["TableProMSSQLCore", "TableProSQLGrammar", "TableProTestSupport"],
            path: "Tests/TableProMSSQLCoreTests"
        ),
        .testTarget(
            name: "TableProKerberosTests",
            dependencies: ["TableProKerberos"],
            path: "Tests/TableProKerberosTests"
        ),
        .testTarget(
            name: "TableProTLSClientIdentityTests",
            dependencies: ["TableProTLSClientIdentity", "TableProTLSTestFixtures", "TableProTestSupport"],
            path: "Tests/TableProTLSClientIdentityTests"
        ),
        .testTarget(
            name: "TableProGoogleCloudTests",
            dependencies: ["TableProGoogleCloud", "TableProTestSupport", "TableProWireIO"],
            path: "Tests/TableProGoogleCloudTests"
        ),
        .testTarget(
            name: "TableProSyncTests",
            dependencies: ["TableProSync", "TableProSyncTransport", "TableProModels", "TableProSSHTransport"],
            path: "Tests/TableProSyncTests"
        ),
        .testTarget(
            name: "TableProPluginKitTests",
            dependencies: ["TableProPluginKit", "TableProSQLQuoting", "TableProTLSTestFixtures"],
            path: "Tests/TableProPluginKitTests"
        ),
        .testTarget(
            name: "TableProMySQLCoreTests",
            dependencies: ["TableProMySQLCore"],
            path: "Tests/TableProMySQLCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProPostgreSQLCoreTests",
            dependencies: ["TableProPostgreSQLCore"],
            path: "Tests/TableProPostgreSQLCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProMemcachedCoreTests",
            dependencies: ["TableProMemcachedCore"],
            path: "Tests/TableProMemcachedCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProDocumentPathTests",
            dependencies: ["TableProDocumentPath"],
            path: "Tests/TableProDocumentPathTests"
        ),
        .testTarget(
            name: "TableProRedisCoreTests",
            dependencies: ["TableProRedisCore"],
            path: "Tests/TableProRedisCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProHTTPTests",
            dependencies: ["TableProHTTP", "TableProTestSupport", "TableProTLSClientIdentity", "TableProTLSTestFixtures", "TableProWireIO"],
            path: "Tests/TableProHTTPTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProSnowflakeCoreTests",
            dependencies: ["TableProSnowflakeCore", "TableProHTTP"],
            path: "Tests/TableProSnowflakeCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProWireIOTests",
            dependencies: ["TableProWireIO"],
            path: "Tests/TableProWireIOTests"
        ),
        .testTarget(
            name: "TableProGzipTests",
            dependencies: ["TableProGzip", "TableProWireIO"],
            path: "Tests/TableProGzipTests"
        ),
        .testTarget(
            name: "TableProKafkaCoreTests",
            dependencies: ["TableProKafkaCore", "TableProWireIO"],
            path: "Tests/TableProKafkaCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProCassandraCoreTests",
            dependencies: ["TableProCassandraCore", "TableProSQLGrammar"],
            path: "Tests/TableProCassandraCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProElasticsearchCoreTests",
            dependencies: ["TableProElasticsearchCore", "TableProWireIO"],
            path: "Tests/TableProElasticsearchCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProEtcdCoreTests",
            dependencies: ["TableProEtcdCore"],
            path: "Tests/TableProEtcdCoreTests",
            swiftSettings: pluginCoreSettings
        ),
        .testTarget(
            name: "TableProDuckDBCoreTests",
            dependencies: ["TableProDuckDBCore"],
            path: "Tests/TableProDuckDBCoreTests",
            swiftSettings: pluginCoreSettings
        )
    ]
)
