import Foundation
import TableProPluginKit

extension PluginDriverAdapter {
    nonisolated static func databaseMetadata(
        _ pluginMeta: PluginDatabaseMetadata,
        systemDatabaseNames: Set<String>
    ) -> DatabaseMetadata {
        let isSystem = pluginMeta.isSystemDatabase || systemDatabaseNames.contains(pluginMeta.name)
        return DatabaseMetadata(
            id: pluginMeta.name,
            name: pluginMeta.name,
            tableCount: pluginMeta.tableCount,
            sizeBytes: pluginMeta.sizeBytes,
            lastAccessed: nil,
            isSystemDatabase: isSystem,
            icon: isSystem ? "gearshape" : "cylinder"
        )
    }
}
