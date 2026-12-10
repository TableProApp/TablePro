import Foundation
import TableProPluginKit

extension PluginDriverAdapter {
    // A plugin built before kit 49 names no server, so the connection's type stands in for it, without a version.
    var fallbackServerIdentity: PluginServerIdentity {
        PluginServerIdentity(
            product: PluginMetadataRegistry.shared.snapshot(for: connection.type)?.displayName ?? connection.type.rawValue
        )
    }
}
