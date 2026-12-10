import Combine
import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class UnreachableRegistryProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var storedCount = 0

    static var requestCount: Int {
        lock.withLock { storedCount }
    }

    static func reset() {
        lock.withLock { storedCount = 0 }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.withLock { Self.storedCount += 1 }
        guard let url = request.url,
              let response = HTTPURLResponse(url: url, statusCode: 500, httpVersion: nil, headerFields: nil) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data())
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

@Suite("Driver unavailability", .serialized)
@MainActor
struct DriverUnavailabilityTests {
    private func makeManager() throws -> (manager: PluginManager, root: URL) {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("DriverUnavailability-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let manager = PluginManager(
            builtInPluginsURL: nil,
            userPluginsDir: root.appendingPathComponent("Plugins", isDirectory: true)
        )
        manager.hasFinishedInitialLoad = true
        return (manager, root)
    }

    private func makeEntry(id: String, name: String, typeId: String) -> PluginEntry {
        PluginEntry(
            id: id,
            bundle: Bundle.main,
            url: URL(fileURLWithPath: "/tmp/\(id).tableplugin"),
            source: .userInstalled,
            name: name,
            version: "1.0.0",
            pluginDescription: "",
            capabilities: [.databaseDriver],
            databaseTypeId: typeId,
            additionalTypeIds: [],
            pluginIconName: "puzzlepiece",
            defaultPort: nil,
            exportFormatId: nil,
            importFormatId: nil
        )
    }

    private func makeRejection(typeId: String, isOutdated: Bool, reason: String) -> RejectedPlugin {
        RejectedPlugin(
            url: URL(fileURLWithPath: "/tmp/rejected-\(UUID().uuidString).tableplugin"),
            bundleId: "com.example.rejected",
            registryId: nil,
            name: "Rejected Driver",
            reason: reason,
            isOutdated: isOutdated,
            providedDatabaseTypeIds: [typeId]
        )
    }

    private func makeUnreachableRegistry() throws -> RegistryClient {
        UnreachableRegistryProtocol.reset()
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [UnreachableRegistryProtocol.self]
        let manifestURL = try #require(URL(string: "https://registry.invalid/\(UUID().uuidString)/plugins/v3.json"))
        return RegistryClient(manifestURL: manifestURL, session: URLSession(configuration: config))
    }

    @Test("A type no plugin, curated entry or registry entry answers is unrecognized")
    func unrecognizedType() throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }

        let type = DatabaseType(rawValue: "MicrosoftSQLServer")

        #expect(manager.driverUnavailability(for: type, registryManifest: nil) == .unknownType)
        #expect(ConnectionFailureClassifier.recoveryAction(for: manager.driverUnavailableError(for: type)) == .editConnection)
    }

    @Test("A type only the registry knows is installable, not unrecognized")
    func registryOnlyTypeIsNotInstalled() throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }
        let typeId = "FutureDB-\(UUID().uuidString)"
        let json = """
        {
            "schemaVersion": 3,
            "retainFromPluginKit": 39,
            "plugins": [{
                "id": "com.example.future",
                "name": "Future Driver",
                "databaseTypeIds": ["\(typeId)"],
                "exportFormatIds": [],
                "releases": []
            }]
        }
        """
        let manifest = try JSONDecoder().decode(RegistryManifest.self, from: Data(json.utf8))
        let type = DatabaseType(rawValue: typeId)

        #expect(manager.driverUnavailability(for: type, registryManifest: manifest) == .notInstalled)
        #expect(manager.driverUnavailability(for: type, registryManifest: nil) == .unknownType)
    }

    @Test("An installed plugin with no driver failed to load, with the recorded reason")
    func installedPluginThatFailedToLoad() throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }
        let typeId = "LoadFailDB-\(UUID().uuidString)"
        manager.plugins = [makeEntry(id: "com.example.loadfail", name: "Load Fail", typeId: typeId)]
        manager.rejectedPlugins = [makeRejection(typeId: typeId, isOutdated: false, reason: "bad signature")]

        #expect(manager.driverUnavailability(for: DatabaseType(rawValue: typeId)) == .failedToLoad(
            pluginId: "com.example.loadfail",
            pluginName: "Load Fail",
            reason: "bad signature"
        ))
    }

    @Test("Every installed driver plugin offers its database types")
    func installedPluginTypesAreAvailable() throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }
        manager.plugins = [makeEntry(id: "com.example.mssql", name: "SQL Server Driver", typeId: "SQL Server")]

        #expect(manager.availableDatabaseTypes == [.mssql])
    }

    @Test("A rejected plugin that is not listed is still reported with its reason")
    func rejectedPluginWithoutAnEntry() throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }
        let typeId = "RejectedDB-\(UUID().uuidString)"
        manager.rejectedPlugins = [makeRejection(typeId: typeId, isOutdated: false, reason: "failed the load gate")]

        #expect(manager.driverUnavailability(for: DatabaseType(rawValue: typeId)) == .failedToLoad(
            pluginId: "com.example.rejected",
            pluginName: "Rejected Driver",
            reason: "failed the load gate"
        ))
    }

    @Test("An outdated plugin keeps its update reason")
    func outdatedPlugin() throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }
        let typeId = "OutdatedDB-\(UUID().uuidString)"
        manager.rejectedPlugins = [makeRejection(typeId: typeId, isOutdated: true, reason: "No compatible build yet")]

        #expect(manager.driverUnavailability(for: DatabaseType(rawValue: typeId)) == .outdated(reason: "No compatible build yet"))
        #expect(manager.driverUnavailableError(for: DatabaseType(rawValue: typeId)).errorDescription == "No compatible build yet")
    }

    @Test("A registry type with nothing installed is not installed")
    func registryTypeNotInstalled() throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }

        #expect(manager.driverUnavailability(for: .mssql) == .notInstalled)
        #expect(ConnectionFailureClassifier.recoveryAction(for: manager.driverUnavailableError(for: .mssql)) == .installPlugin)
    }

    @Test("With the registry off by policy, a registry driver says the organization manages plugins and nothing is fetched")
    func managedCatalogFetchesNothing() async throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }
        UnreachableRegistryProtocol.reset()
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [UnreachableRegistryProtocol.self]
        let manifestURL = try #require(URL(string: "https://registry.invalid/\(UUID().uuidString)/plugins/v3.json"))
        let registry = RegistryClient(
            manifestURL: manifestURL,
            session: URLSession(configuration: config),
            catalogAllowed: Just(false).eraseToAnyPublisher()
        )

        try await manager.prepareForConnecting(to: .mssql, registryClient: registry)
        let fetched = await registry.fetch(policy: .mustBeCurrent)
        let passFetched = await registry.fetchWaitingForConnectivity()

        #expect(fetched == nil && passFetched == nil && registry.manifest == nil)
        #expect(UnreachableRegistryProtocol.requestCount == 0)
        #expect(manager.driverUnavailability(for: .mssql, registryManifest: nil, catalogAllowed: false) == .installManagedByOrganization)
        let error = PluginError.pluginInstallManaged(PluginManager.registryDisplayName(of: .mssql))
        #expect(ConnectionFailureClassifier.recoveryAction(for: error) == nil)
        #expect(error.errorDescription?.contains("organization") == true)
    }

    @Test("A bundled type whose plugin never registered failed to load, and says which")
    func bundledTypeWithoutEntry() throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }

        guard case .failedToLoad(let pluginId, let pluginName, _) = manager.driverUnavailability(
            for: .mysql,
            registryManifest: nil
        ) else {
            Issue.record("Expected a bundled type with no entry to read as failed to load")
            return
        }
        #expect(pluginId == nil)
        #expect(pluginName == PluginManager.registryDisplayName(of: .mysql))
    }

    @Test("Connecting never reinstalls a plugin that failed to load")
    func connectingLeavesAFailedPluginInPlace() async throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }
        manager.plugins = [makeEntry(id: "com.example.mssql", name: "SQL Server Driver", typeId: "SQL Server")]
        manager.rejectedPlugins = [makeRejection(typeId: "SQL Server", isOutdated: false, reason: "bad signature")]
        let registry = try makeUnreachableRegistry()

        try await manager.prepareForConnecting(to: .mssql, registryClient: registry)

        #expect(UnreachableRegistryProtocol.requestCount == 0)
        #expect(manager.plugins.map(\.id) == ["com.example.mssql"])
        #expect(manager.driverUnavailableError(for: .mssql).errorDescription?.contains("SQL Server Driver") == true)
    }

    @Test("A rejected bundle that declares no database types takes them from its registry entry")
    func rejectionIdentityComesFromTheRegistry() throws {
        let json = """
        {
            "schemaVersion": 3,
            "retainFromPluginKit": 39,
            "plugins": [{
                "id": "com.example.eager",
                "name": "Eager Driver",
                "databaseTypeIds": ["EagerDB"],
                "exportFormatIds": [],
                "releases": []
            }]
        }
        """
        let manifest = try JSONDecoder().decode(RegistryManifest.self, from: Data(json.utf8))

        #expect(PluginManager.databaseTypeIds(of: nil, registryId: "com.example.eager", manifest: manifest) == ["EagerDB"])
        #expect(PluginManager.databaseTypeIds(of: nil, registryId: nil, manifest: manifest).isEmpty)
        #expect(PluginManager.databaseTypeIds(of: nil, registryId: "com.example.eager", manifest: nil).isEmpty)
    }

    @Test("Connecting to a registry driver this Mac lacks installs nothing, so the window can ask first")
    func connectingLeavesAMissingDriverToThePerson() async throws {
        let (manager, root) = try makeManager()
        defer { try? FileManager.default.removeItem(at: root) }
        let registry = try makeUnreachableRegistry()

        try await manager.prepareForConnecting(to: .mssql, registryClient: registry)

        #expect(manager.plugins.isEmpty)
        let error = manager.driverUnavailableError(for: .mssql)
        guard case .pluginNotInstalled = error else {
            Issue.record("Expected pluginNotInstalled, got \(error)")
            return
        }
        #expect(ConnectionFailureClassifier.recoveryAction(for: error) == .installPlugin)
        let info = ConnectionFailureClassifier.info(for: error)
        #expect(info.title == ConnectionFailureClassifier.missingDriverTitle(PluginManager.registryDisplayName(of: .mssql)))
    }
}
