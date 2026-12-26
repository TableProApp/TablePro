import Foundation
import os
import TableProPluginKit

// A driver built into the app itself, with no `.tableplugin` bundle.
struct CompiledDriver {
    // The id its downloadable plugin had, so a copy still on this Mac is found and the registry never offers one.
    let id: String
    let plugin: any DriverPlugin.Type

    @MainActor static let all = [
        CompiledDriver(id: "com.TablePro.OracleDriver", plugin: OracleEnginePlugin.self)
    ]
}

extension PluginManager {
    func registerCompiledDrivers() {
        for driver in compiledDrivers {
            let plugin = driver.plugin
            plugins.append(PluginEntry(
                id: driver.id,
                bundle: .main,
                url: Bundle.main.bundleURL,
                source: .builtIn,
                name: plugin.pluginName,
                version: Bundle.main.appVersion,
                build: Bundle.main.buildNumber,
                pluginDescription: plugin.pluginDescription,
                capabilities: plugin.capabilities,
                databaseTypeId: plugin.databaseTypeId,
                additionalTypeIds: plugin.additionalDatabaseTypeIds,
                pluginIconName: plugin.iconName,
                defaultPort: plugin.defaultPort,
                exportFormatId: nil,
                importFormatId: nil
            ))
        }
    }

    // Not registered until a connection needs it, as a bundled driver is.
    func compiledDriver(servingTypeId typeId: String) -> CompiledDriver? {
        compiledDrivers.first { driver in
            guard driver.plugin.databaseTypeId == typeId || driver.plugin.additionalDatabaseTypeIds.contains(typeId) else {
                return false
            }
            return plugins.contains { $0.id == driver.id && $0.source == .builtIn }
        }
    }

    func isCompiledDriver(_ pluginId: String) -> Bool {
        compiledDrivers.contains { $0.id == pluginId }
    }

    func activateCompiledDriver(_ driver: CompiledDriver) {
        registerCapabilities(driver.plugin.init(), pluginId: driver.id)
        Self.logger.info("Activated compiled driver '\(driver.id, privacy: .public)' on demand")
    }

    func refuseCompiledDriverFile(_ pluginId: String) throws {
        guard isCompiledDriver(pluginId) else { return }
        throw PluginError.pluginConflict(existingName: plugins.first { $0.id == pluginId }?.name ?? pluginId)
    }
}
