import Foundation
import TableProPluginKit

// Compiled into the app: `CompiledDriver` registers it, and no bundle carries it.
nonisolated final class OracleEnginePlugin: NSObject, TableProPlugin, DriverPlugin, Sendable {
    static let pluginName = "Oracle Driver"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Oracle Database support"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "Oracle"
    static let databaseDisplayName = "Oracle"
    static let iconName = "oracle-icon"
    static let defaultPort = 1_521
    static let sslModesThroughTunnel: [SSLMode] = SSLMode.allCases
    static let additionalConnectionFields = PluginMetadataRegistry.oracleConnectionFields

    static let isDownloadable = false
    static let supportsRenameTable = true
    static let urlSchemes: [String] = ["oracle"]
    static let supportsTriggers = true
    static let supportsRoutines = true
    static let supportsDatabaseTriggerBrowse = true
    static let supportsTriggerEditing = true
    static let pathFieldRole: PathFieldRole = .serviceName
    static let supportsForeignKeyDisable = false
    static let supportsDatabaseSwitching = false
    static let supportsSchemaSwitching = true
    static let schemaSwitchScopesUnqualifiedNames = true
    static let defaultSchemaName = ""
    static let containerEntityName = "Schema"
    static let postConnectActions: [PostConnectAction] = [.selectSchemaFromLastSession]
    static let brandColorHex = "#C3160B"
    static let systemDatabaseNames = PluginMetadataRegistry.oracleSystemSchemaNames
    static let databaseGroupingStrategy: GroupingStrategy = .hierarchicalSchema
    static let columnTypesByCategory = PluginMetadataRegistry.oracleColumnTypes
    static let sqlDialect: SQLDialectDescriptor? = PluginMetadataRegistry.oracleDialect
    static let explainVariants: [ExplainVariant] = [
        .driverPlan(
            id: OracleExplainVariant.estimated.rawValue,
            label: String(localized: "Estimated Plan"),
            format: .oraclePlanRows,
            runsStatement: false
        ),
        .driverPlan(
            id: OracleExplainVariant.actual.rawValue,
            label: String(localized: "Actual Plan"),
            format: .oraclePlanRows,
            runsStatement: true
        )
    ]

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        OracleEngineDriver(config: config)
    }
}
