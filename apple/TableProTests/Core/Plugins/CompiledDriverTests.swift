import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class StubCompiledPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Stub"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Test plugin"
    static let capabilities: [PluginCapability] = [.databaseDriver]
    static let databaseTypeId = "compiled-stub-db"
    static let databaseDisplayName = "Stub"
    static let iconName = "cylinder"
    static let defaultPort = 9_999

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        OracleEngineDriver(config: config)
    }
}

@MainActor
struct CompiledDriverTests {
    private static let oracleId = "com.TablePro.OracleDriver"

    private func withPluginsFolder(_ body: (URL) async throws -> Void) async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("CompiledDriverTests-\(UUID().uuidString)", isDirectory: true)
        let plugins = root.appendingPathComponent("Plugins", isDirectory: true)
        try FileManager.default.createDirectory(at: plugins, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try await body(plugins)
    }

    @discardableResult
    private func writeDownloadedDriver(in folder: URL, kit: Int = PluginManager.currentPluginKitVersion) throws -> URL {
        let url = folder.appendingPathComponent("OracleDriver.tableplugin", isDirectory: true)
        let contents = url.appendingPathComponent("Contents", isDirectory: true)
        try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
        let info: [String: Any] = [
            "CFBundleIdentifier": Self.oracleId,
            "CFBundleShortVersionString": "99.0",
            "CFBundleVersion": "99999999",
            "TableProPluginKitVersion": kit,
            "TableProProvidesDatabaseTypeIds": ["Oracle"],
        ]
        try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
            .write(to: contents.appendingPathComponent("Info.plist"))
        return url
    }

    @Test("Oracle is offered from launch as a built-in driver")
    func oracleIsBuiltIn() async throws {
        try await withPluginsFolder { folder in
            let manager = PluginManager(builtInPluginsURL: nil, userPluginsDir: folder)
            #expect(!manager.isDriverInstalled(for: .oracle))

            manager.loadPlugins()
            await manager.waitForInitialLoad()

            let entry = try #require(manager.installedEntry(servingTypeId: "Oracle"))
            #expect(entry.source == .builtIn)
            #expect(manager.isDriverInstalled(for: .oracle))
            #expect(manager.driverPlugins["Oracle"] == nil)
            #expect(manager.compiledDriver(servingTypeId: "Oracle")?.plugin is OracleEnginePlugin.Type)
        }
    }

    // On a type of its own: activating Oracle here would change the metadata every other suite reads.
    @Test("A compiled driver is made on first use, and one instance serves from then on")
    func activatesOnFirstUse() async throws {
        try await withPluginsFolder { folder in
            let stub = CompiledDriver(id: "com.example.stub", plugin: StubCompiledPlugin.self)
            let manager = PluginManager(builtInPluginsURL: nil, userPluginsDir: folder, compiledDrivers: [stub])
            defer { PluginMetadataRegistry.shared.unregister(typeId: StubCompiledPlugin.databaseTypeId) }
            manager.loadPlugins()
            await manager.waitForInitialLoad()
            #expect(manager.driverPlugins.isEmpty)

            let type = DatabaseType(rawValue: StubCompiledPlugin.databaseTypeId)
            let first = try #require(manager.driverPlugin(for: type) as? StubCompiledPlugin)
            #expect(manager.driverPlugin(for: type) as? StubCompiledPlugin === first)
        }
    }

    @Test("A downloaded Oracle plugin is cleared away, whatever its build and kit, and nothing about it is reported", arguments: [
        PluginManager.currentPluginKitVersion, 1,
    ])
    func downloadedCopyIsRemoved(kit: Int) async throws {
        try await withPluginsFolder { folder in
            let url = try writeDownloadedDriver(in: folder, kit: kit)
            let manager = PluginManager(builtInPluginsURL: nil, userPluginsDir: folder)
            manager.saveRegistryMetadata(pluginId: Self.oracleId, pluginURL: url)

            manager.loadPlugins()
            await manager.waitForInitialLoad()

            #expect(!FileManager.default.fileExists(atPath: url.path))
            #expect(PluginManager.readRegistryMetadata(for: url) == nil)
            #expect(manager.plugins.filter { $0.serves("Oracle") }.map(\.source) == [.builtIn])
            #expect(manager.rejectedPlugins.isEmpty)
            #expect(manager.lazyDriverURLs.isEmpty)
            #expect(manager.compiledDriver(servingTypeId: "Oracle")?.plugin is OracleEnginePlugin.Type)
        }
    }

    @Test("An update staged for the downloaded plugin goes the same way")
    func stagedUpdateIsRemoved() async throws {
        try await withPluginsFolder { folder in
            let staged = PluginInstaller.stagedUpdateDirectory(for: Self.oracleId, in: folder)
            try FileManager.default.createDirectory(at: staged, withIntermediateDirectories: true)
            try writeDownloadedDriver(in: staged)
            let manager = PluginManager(builtInPluginsURL: nil, userPluginsDir: folder)

            manager.loadPlugins()
            await manager.waitForInitialLoad()

            let left = try FileManager.default.contentsOfDirectory(atPath: folder.path).filter { $0.hasSuffix(".tableplugin") }
            #expect(left.isEmpty)
            #expect(manager.plugins.map(\.id) == [Self.oracleId])
        }
    }

    @Test("The built-in driver is never updated from the registry, at launch or for an app update")
    func neverUpdated() async throws {
        try await withPluginsFolder { folder in
            let manager = PluginManager(builtInPluginsURL: nil, userPluginsDir: folder)
            manager.loadPlugins()
            await manager.waitForInitialLoad()

            #expect(manager.registryUpdateTargets(appBuild: .max).isEmpty)
            #expect(manager.appUpdateStagingTargets(appBuild: .max).isEmpty)
        }
    }

    @Test("Opening an old copy of the plugin is refused as a duplicate of the built-in driver")
    func openedCopyIsRefused() async throws {
        try await withPluginsFolder { folder in
            let manager = PluginManager(builtInPluginsURL: nil, userPluginsDir: folder)
            manager.loadPlugins()
            await manager.waitForInitialLoad()

            #expect(throws: PluginError.self) { try manager.refuseCompiledDriverFile(Self.oracleId) }
            #expect(throws: Never.self) { try manager.refuseCompiledDriverFile("com.example.other") }
        }
    }

    @Test("Oracle is no longer a type the app downloads a plugin for")
    func notDownloadable() {
        #expect(!DatabaseType.oracle.isDownloadablePlugin)
    }

    @Test("The connection form keeps every field a saved Oracle connection stores")
    func storedFieldIds() {
        #expect(OracleEnginePlugin.additionalConnectionFields.map(\.id) == [
            "oracleConnectionType", "oracleServiceName", "oracleSID", "oracleRole", "oracleNetworkEncryption",
        ])
    }

    @Test("Each failure a person can act on comes with a title, and a plain query error does not")
    func diagnostics() {
        let plugin = OracleEnginePlugin()
        #expect(plugin.diagnose(error: OracleEngineError(.loginTimedOut))?.title.isEmpty == false)
        #expect(plugin.diagnose(error: OracleEngineError(.listenerRedirectFailed(.throughTunnel, target: "n2:1521")))?
            .diagnosticInfo.map(\.value) == ["n2:1521"])
        #expect(plugin.diagnose(error: OracleEngineError(.queryFailed("ORA-00942"))) == nil)
        #expect(plugin.diagnose(error: CancellationError()) == nil)
    }
}
