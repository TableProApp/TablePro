//
//  PluginManager+DriverAvailability.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal enum DriverUnavailability: Equatable, Sendable {
    case unknownType
    case failedToLoad(pluginId: String?, pluginName: String, reason: String?)
    case outdated(reason: String)
    case notInstalled
    // A registry driver not installed while PluginCatalogAllowed=false keeps the registry off.
    case installManagedByOrganization
}

extension PluginManager {
    func installedEntry(servingTypeId typeId: String) -> PluginEntry? {
        plugins.first { $0.serves(typeId) }
    }

    func driverUnavailability(
        for databaseType: DatabaseType,
        registryManifest: RegistryManifest? = RegistryClient.shared.manifest,
        catalogAllowed: Bool = RegistryClient.shared.allowsCatalog
    ) -> DriverUnavailability {
        let typeId = databaseType.pluginTypeId
        if let entry = installedEntry(servingTypeId: typeId), !entry.serves(databaseType.rawValue) {
            return .outdated(reason: String(
                format: String(localized: "The installed %1$@ does not support %2$@. Update it in Settings > Plugins."),
                entry.name,
                Self.registryDisplayName(of: databaseType)
            ))
        }
        if let entry = installedEntry(servingTypeId: typeId) {
            let rejection = rejectedPlugins.first { $0.providedDatabaseTypeIds.contains(typeId) }
            return .failedToLoad(pluginId: entry.id, pluginName: entry.name, reason: rejection?.reason)
        }
        if let rejection = rejectedPlugins.first(where: { $0.providedDatabaseTypeIds.contains(typeId) }) {
            if rejection.isOutdated {
                return .outdated(reason: rejection.reason)
            }
            return .failedToLoad(pluginId: rejection.bundleId, pluginName: rejection.name, reason: rejection.reason)
        }
        if databaseType.isDownloadablePlugin || Self.registryPlugin(forTypeId: typeId, in: registryManifest) != nil {
            return catalogAllowed ? .notInstalled : .installManagedByOrganization
        }
        guard PluginMetadataRegistry.shared.snapshot(for: databaseType) != nil else {
            return .unknownType
        }
        return .failedToLoad(pluginId: nil, pluginName: Self.registryDisplayName(of: databaseType), reason: nil)
    }

    // The registry lists no size, so the release's own headers give it. Nil when the registry or the host is out of reach.
    func driverDownloadSize(for databaseType: DatabaseType, registryClient: RegistryClient = .shared) async -> Int64? {
        await registryClient.fetch(policy: .ifStale)
        guard let registryPlugin = Self.registryPlugin(forTypeId: databaseType.pluginTypeId, in: registryClient.manifest),
              let release = try? Self.newestRelease(of: registryPlugin),
              let url = URL(string: release.url), url.scheme == "https" else { return nil }
        var request = URLRequest(url: url)
        request.httpMethod = "HEAD"
        guard let (_, response) = try? await registryClient.session.data(for: request),
              let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              http.expectedContentLength > 0 else { return nil }
        return http.expectedContentLength
    }

    nonisolated static func registryDisplayName(of databaseType: DatabaseType) -> String {
        PluginMetadataRegistry.shared.snapshot(for: databaseType)?.displayName ?? databaseType.rawValue
    }

    func driverUnavailableError(for databaseType: DatabaseType) -> PluginError {
        switch driverUnavailability(for: databaseType) {
        case .unknownType:
            return .unknownDatabaseType(databaseType.rawValue)
        case .failedToLoad(let pluginId, let pluginName, let reason):
            return .pluginLoadFailed(pluginId: pluginId, pluginName: pluginName, reason: reason)
        case .outdated(let reason):
            return .pluginUpdateUnavailable(reason: reason)
        case .notInstalled:
            return .pluginNotInstalled(Self.registryDisplayName(of: databaseType))
        case .installManagedByOrganization:
            return .pluginInstallManaged(Self.registryDisplayName(of: databaseType))
        }
    }
}

extension PluginEntry {
    func serves(_ typeId: String) -> Bool {
        databaseTypeId == typeId || additionalTypeIds.contains(typeId)
    }
}
