import Combine
import Foundation
import os
import Security
import SwiftUI
import TableProPluginKit

@MainActor
final class PluginManager: ObservableObject {
    static let shared = PluginManager()
    nonisolated static let currentPluginKitVersion = pluginKitVersion(infoKey: "TableProPluginKitVersion")

    nonisolated static let minimumCompatiblePluginKitVersion = pluginKitVersion(
        infoKey: "TableProPluginKitMinimumVersion"
    )

    nonisolated private static func pluginKitVersion(infoKey: String) -> Int {
        guard let value = Bundle.main.object(forInfoDictionaryKey: infoKey) as? String,
              let version = Int(value) else {
            preconditionFailure("Info.plist has no integer \(infoKey); Configs/PluginKit.xcconfig sets it")
        }
        return version
    }

    private let builtInPluginsURL: URL?
    internal let userPluginsDir: URL
    internal let registryInstaller: any RegistryPluginInstalling
    internal let isUpdatingEnabled: Bool
    internal let compiledDrivers: [CompiledDriver]

    @Published internal(set) var plugins: [PluginEntry] = []

    @Published internal(set) var stagedPluginIds: Set<String> = []

    internal let installTracker: PluginInstallTracker

    var isInstalling: Bool {
        installTracker.isInstalling
    }

    internal(set) var hasFinishedInitialLoad = false {
        didSet {
            if hasFinishedInitialLoad {
                let pending = initialLoadWaiters
                initialLoadWaiters.removeAll()
                for waiter in pending {
                    waiter.continuation.resume()
                }
            }
        }
    }

    private var initialLoadWaiters: [LoadWaiter] = []

    private struct LoadWaiter {
        let id: UUID
        let continuation: CheckedContinuation<Void, Never>
    }

    // Until `loadPlugins()` runs, no load is in flight and a wait could only time out.
    private var hasStartedInitialLoad = false

    private let initialLoadClock: any Clock<Duration>

    func waitForInitialLoad() async {
        guard hasStartedInitialLoad, !hasFinishedInitialLoad else { return }
        let waiterId = UUID()
        let clock = initialLoadClock
        let timeoutTask = Task { [weak self] in
            try? await clock.sleep(for: .seconds(10))
            self?.resumeWaiter(id: waiterId)
        }
        defer { timeoutTask.cancel() }
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            if hasFinishedInitialLoad {
                continuation.resume()
                return
            }
            initialLoadWaiters.append(LoadWaiter(id: waiterId, continuation: continuation))
        }
    }

    private func resumeWaiter(id: UUID) {
        guard let index = initialLoadWaiters.firstIndex(where: { $0.id == id }) else { return }
        let waiter = initialLoadWaiters.remove(at: index)
        waiter.continuation.resume()
    }

    @Published internal(set) var rejectedPlugins: [RejectedPlugin] = []

    @Published var needsRestart: Bool = false

    @Published internal(set) var driverPlugins: [String: any DriverPlugin] = [:]

    @Published internal(set) var exportPlugins: [String: any ExportFormatPlugin] = [:]

    @Published internal(set) var importPlugins: [String: any ImportFormatPlugin] = [:]

    @Published internal(set) var pluginInstances: [String: any TableProPlugin] = [:]

    nonisolated static let logger = Logger(subsystem: "com.TablePro", category: "PluginManager")

    @Published private var pendingPluginURLs: [(url: URL, source: PluginSource)] = []

    private(set) var lazyDriverURLs: [String: URL] = [:]
    private var lazyExportURLs: [String: URL] = [:]
    private var lazyImportURLs: [String: URL] = [:]
    private var activatedBundleIds: Set<String> = []
    // Bundles already taken through the load gate off the main actor, so activation skips a second check.
    private var gatedBundleURLs: Set<URL> = []

    internal var registryUpdateTask: Task<Void, Never>?
    internal var registryUpdateAttempts = 0
    // A download the person cancelled waits for the next launch; a retry pass must not start it again.
    internal var cancelledRegistryUpdateIds: Set<String> = []
    internal var installsInFlight: Set<String> = []

    // Held while the pass or a connection installs rejected plugins, never during a manifest fetch or a staging download.
    internal var isRepairingRejectedPlugins = false {
        didSet {
            guard !isRepairingRejectedPlugins else { return }
            let waiters = rejectedRepairWaiters
            rejectedRepairWaiters.removeAll()
            waiters.forEach { $0.resume() }
        }
    }

    internal var rejectedRepairWaiters: [CheckedContinuation<Void, Never>] = []

    internal var pendingSignatureChecks: [URL] = []

    @Published var queryBuildingDriverCache: [String: (any PluginDatabaseDriver)?] = [:]

    init(
        builtInPluginsURL: URL? = Bundle.main.builtInPlugInsURL,
        userPluginsDir: URL = PluginManager.defaultUserPluginsDir(),
        registryInstaller: any RegistryPluginInstalling = PluginInstaller.shared,
        installTracker: PluginInstallTracker = .shared,
        initialLoadClock: any Clock<Duration> = ContinuousClock(),
        isUpdatingEnabled: Bool = SoftwareUpdater.isUpdatingEnabled,
        compiledDrivers: [CompiledDriver] = CompiledDriver.all
    ) {
        self.builtInPluginsURL = builtInPluginsURL
        self.userPluginsDir = userPluginsDir
        self.registryInstaller = registryInstaller
        self.installTracker = installTracker
        self.initialLoadClock = initialLoadClock
        self.isUpdatingEnabled = isUpdatingEnabled
        self.compiledDrivers = compiledDrivers
    }

    nonisolated static func defaultUserPluginsDir() -> URL {
        AppStorageEnvironment.shared.applicationSupportRoot
            .appendingPathComponent("TablePro/Plugins", isDirectory: true)
    }

    struct RegistryMetadata: Codable {
        let pluginId: String
    }

    nonisolated private static func metadataURL(for pluginURL: URL) -> URL {
        pluginURL.deletingLastPathComponent()
            .appendingPathComponent(pluginURL.lastPathComponent + ".metadata.json")
    }

    nonisolated static func readRegistryMetadata(for pluginURL: URL) -> RegistryMetadata? {
        let url = metadataURL(for: pluginURL)
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(RegistryMetadata.self, from: data)
    }

    func saveRegistryMetadata(pluginId: String, pluginURL: URL) {
        let metadata = RegistryMetadata(pluginId: pluginId)
        let url = Self.metadataURL(for: pluginURL)
        do {
            let data = try JSONEncoder().encode(metadata)
            try data.write(to: url, options: .atomic)
        } catch {
            Self.logger.error("Failed to save registry metadata for \(pluginId): \(error.localizedDescription)")
        }
    }

    func removeRegistryMetadata(for pluginURL: URL) {
        let url = Self.metadataURL(for: pluginURL)
        do {
            try FileManager.default.removeItem(at: url)
        } catch CocoaError.fileNoSuchFile {
            // Already gone, nothing to log.
        } catch {
            Self.logger.error("Failed to remove registry metadata at \(url.lastPathComponent): \(error.localizedDescription)")
        }
    }

    func loadPlugins() {
        hasStartedInitialLoad = true
        Self.applyStagedUpdates(in: userPluginsDir)
        cleanStaleStagingArtifacts()
        registerCompiledDrivers()
        discoverAllPlugins()

        var lazyPending: [(url: URL, source: PluginSource, manifest: PluginManifest)] = []
        var eagerPending: [(url: URL, source: PluginSource)] = []
        for entry in pendingPluginURLs {
            if let bundle = Bundle(url: entry.url),
               let manifest = PluginManifest(bundle: bundle),
               manifest.supportsLazyLoad {
                lazyPending.append((url: entry.url, source: entry.source, manifest: manifest))
            } else {
                eagerPending.append(entry)
                if entry.source == .userInstalled, let bundleId = Bundle(url: entry.url)?.bundleIdentifier {
                    Self.logger.warning("Plugin '\(bundleId)' declared no TableProProvides* capability keys in Info.plist; eager loading will block startup. Add TableProProvidesDatabaseTypeIds / ExportFormatIds / ImportFormatIds for lazy load.")
                }
            }
        }
        pendingPluginURLs.removeAll()

        for entry in lazyPending {
            registerLazyManifest(at: entry.url, source: entry.source, manifest: entry.manifest)
        }

        let lazyCount = lazyPending.count
        Task {
            let loaded = await Self.validateAndLoadBundles(eagerPending)
            self.recordEagerLoadFailures(loaded.failures)
            let validated = loaded.validated
            self.registerValidatedBundles(validated)
            self.hasFinishedInitialLoad = true
            let eagerCount = validated.count
            Self.logger.info("Loaded \(self.plugins.count) plugin(s): \(lazyCount) lazy + \(eagerCount) eager (\(self.driverPlugins.count) driver(s) active, \(self.exportPlugins.count) export(s) active, \(self.importPlugins.count) import(s) active)")

            self.scheduleRegistryUpdatePass()
        }
    }

    private func cleanStaleStagingArtifacts() {
        let stagingRoot = PluginInstaller.stagingRoot(for: userPluginsDir)
        let stagedUpdatesRoot = PluginInstaller.stagedUpdatesRoot(for: userPluginsDir)
        let pluginsDir = userPluginsDir
        Task.detached(priority: .utility) {
            let fm = FileManager.default
            if let stagingContents = try? fm.contentsOfDirectory(
                at: stagingRoot,
                includingPropertiesForKeys: nil,
                options: [.skipsHiddenFiles]
            ) {
                for item in stagingContents where item.lastPathComponent != stagedUpdatesRoot.lastPathComponent {
                    try? fm.removeItem(at: item)
                }
            }
            if let pluginContents = try? fm.contentsOfDirectory(
                at: pluginsDir,
                includingPropertiesForKeys: nil,
                options: [.skipsHiddenFiles]
            ) {
                for item in pluginContents where item.pathExtension == "bak" {
                    try? fm.removeItem(at: item)
                }
            }
        }
    }

    private func registerLazyManifest(at url: URL, source: PluginSource, manifest: PluginManifest) {
        guard let bundle = Bundle(url: url) else { return }
        let bundleId = manifest.bundleId
        let primaryTypeId = manifest.providedDatabaseTypeIds.first
        let additionalTypeIds = Array(manifest.providedDatabaseTypeIds.dropFirst())
        let registrySnapshot = primaryTypeId.flatMap {
            PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: $0)
        }

        var capabilities: [PluginCapability] = []
        if !manifest.providedDatabaseTypeIds.isEmpty { capabilities.append(.databaseDriver) }
        if !manifest.providedExportFormatIds.isEmpty { capabilities.append(.exportFormat) }
        if !manifest.providedImportFormatIds.isEmpty { capabilities.append(.importFormat) }

        let info = bundle.infoDictionary ?? [:]
        let version = (info["CFBundleShortVersionString"] as? String) ?? "0.0.0"
        let displayName = registrySnapshot?.displayName
            ?? Self.declaredDisplayName(in: info)
            ?? Self.formatDisplayName(manifest: manifest)
            ?? bundleId.split(separator: ".").last.map(String.init)
            ?? bundleId
        let pluginIconName = Self.iconName(forPrimaryTypeId: primaryTypeId)
        let defaultPort = registrySnapshot?.defaultPort
        let pluginDescription = registrySnapshot?.connection.tagline ?? ""

        let entry = PluginEntry(
            id: bundleId,
            bundle: bundle,
            url: url,
            source: source,
            name: displayName,
            version: version,
            build: Self.bundleBuild(at: url),
            pluginDescription: pluginDescription,
            capabilities: capabilities,
            databaseTypeId: primaryTypeId,
            additionalTypeIds: additionalTypeIds,
            pluginIconName: pluginIconName,
            defaultPort: defaultPort,
            exportFormatId: manifest.providedExportFormatIds.first,
            importFormatId: manifest.providedImportFormatIds.first
        )
        plugins.append(entry)

        for typeId in manifest.providedDatabaseTypeIds {
            lazyDriverURLs[typeId] = url
        }
        for formatId in manifest.providedExportFormatIds {
            lazyExportURLs[formatId] = url
        }
        for formatId in manifest.providedImportFormatIds {
            lazyImportURLs[formatId] = url
        }
        Self.logger.debug("Registered lazy plugin '\(bundleId)': drivers=\(manifest.providedDatabaseTypeIds), exports=\(manifest.providedExportFormatIds), imports=\(manifest.providedImportFormatIds)")
    }

    nonisolated static func iconName(forPrimaryTypeId typeId: String?) -> String {
        typeId.flatMap { PluginMetadataRegistry.shared.snapshot(forRegisteredTypeId: $0)?.iconName } ?? "puzzlepiece"
    }

    // check-plugin-provides.py stamps pluginName here, so a plugin is named before its code loads.
    nonisolated static func declaredDisplayName(in info: [String: Any]) -> String? {
        guard let name = info["CFBundleDisplayName"] as? String else { return nil }
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    nonisolated static func formatDisplayName(manifest: PluginManifest) -> String? {
        if let formatId = manifest.providedExportFormatIds.first {
            return String(format: String(localized: "%@ Export"), formatId.uppercased())
        }
        if let formatId = manifest.providedImportFormatIds.first {
            return String(format: String(localized: "%@ Import"), formatId.uppercased())
        }
        return nil
    }

    nonisolated static func rejectedDisplayName(at url: URL) -> String {
        declaredDisplayName(in: infoPlist(at: url)) ?? url.deletingPathExtension().lastPathComponent
    }

    // A plugin the app would refuse to activate stops being offered as an installed one.
    internal func withdrawPlugin(at url: URL, reason: Error) {
        let manifest = Bundle(url: url).flatMap { PluginManifest(bundle: $0) }

        plugins.removeAll { $0.url == url }
        rebuildLazyRegistrations()

        guard !rejectedPlugins.contains(where: { $0.url == url }) else { return }
        let name = Self.declaredDisplayName(in: Self.infoPlist(at: url)) ?? manifest?.bundleId ?? url.deletingPathExtension().lastPathComponent
        let registryId = Self.readRegistryMetadata(for: url)?.pluginId
        rejectedPlugins.append(RejectedPlugin(
            url: url,
            bundleId: manifest?.bundleId,
            registryId: registryId,
            name: name,
            reason: reason.localizedDescription,
            isOutdated: false,
            providedDatabaseTypeIds: Self.databaseTypeIds(of: Bundle(url: url), registryId: registryId)
        ))
    }

    // Rebuilt rather than filtered by URL: two bundles may declare one key, and dropping the removed one's
    // keys would leave the other listed but unreachable for the rest of the process.
    internal func rebuildLazyRegistrations() {
        lazyDriverURLs = [:]
        gatedBundleURLs = []
        lazyExportURLs = [:]
        lazyImportURLs = [:]

        for entry in plugins {
            guard let bundle = Bundle(url: entry.url),
                  let manifest = PluginManifest(bundle: bundle),
                  manifest.supportsLazyLoad else { continue }
            for typeId in manifest.providedDatabaseTypeIds {
                lazyDriverURLs[typeId] = entry.url
            }
            for formatId in manifest.providedExportFormatIds {
                lazyExportURLs[formatId] = entry.url
            }
            for formatId in manifest.providedImportFormatIds {
                lazyImportURLs[formatId] = entry.url
            }
        }
    }

    func activateDriver(databaseTypeId typeId: String) {
        guard driverPlugins[typeId] == nil else { return }
        if let compiled = compiledDriver(servingTypeId: typeId) {
            activateCompiledDriver(compiled)
            return
        }
        guard let url = lazyDriverURLs[typeId] else { return }
        activateLazyBundle(at: url)
    }

    func activateExportFormat(_ formatId: String) {
        guard exportPlugins[formatId] == nil else { return }
        guard let url = lazyExportURLs[formatId] else { return }
        activateLazyBundle(at: url)
    }

    func activateImportFormat(_ formatId: String) {
        guard importPlugins[formatId] == nil else { return }
        guard let url = lazyImportURLs[formatId] else { return }
        activateLazyBundle(at: url)
    }

    func allLazyExportFormatIds() -> [String] {
        Array(lazyExportURLs.keys)
    }

    func allLazyImportFormatIds() -> [String] {
        Array(lazyImportURLs.keys)
    }

    // The signature check and dlopen of a plugin hold the thread for hundreds of milliseconds the first time
    // a launch reads its file, so a connect or a Settings page does both here and leaves only registration to main.
    func loadLazyDriverExecutable(typeId: String) async {
        guard driverPlugins[typeId] == nil, let url = lazyDriverURLs[typeId], !gatedBundleURLs.contains(url) else { return }
        guard await loadLazyBundleExecutable(at: url) else { return }
        gatedBundleURLs.insert(url)
    }

    // Only a driver load records the gate (plugin_gated_bundle_insert), so activation checks a format again,
    // but the dlopen has already happened here.
    func loadLazyExportExecutable(formatId: String) async {
        guard exportPlugins[formatId] == nil, let url = lazyExportURLs[formatId] else { return }
        await loadLazyBundleExecutable(at: url)
    }

    func loadLazyImportExecutable(formatId: String) async {
        guard importPlugins[formatId] == nil, let url = lazyImportURLs[formatId] else { return }
        await loadLazyBundleExecutable(at: url)
    }

    @discardableResult
    private func loadLazyBundleExecutable(at url: URL) async -> Bool {
        let source = plugins.first(where: { $0.url == url })?.source ?? .userInstalled
        do {
            _ = try await Self.validateAndLoadBundleAsync(at: url, source: source)
            return true
        } catch {
            // Activation runs the gate again on the main actor and records the rejection there.
            Self.logger.error("Loading plugin '\(url.lastPathComponent)' ahead of activation failed: \(error.localizedDescription)")
            return false
        }
    }

    func activateLazyBundle(at url: URL) {
        guard let bundle = Bundle(url: url) else { return }
        let bundleId = bundle.bundleIdentifier ?? url.lastPathComponent
        guard !activatedBundleIds.contains(bundleId) else { return }

        let entry = plugins.first(where: { $0.id == bundleId })

        if !gatedBundleURLs.contains(url) || !bundle.isLoaded {
            do {
                try assertLoadable(bundle, source: entry?.source ?? .userInstalled)
            } catch {
                Self.logger.error("Refusing to activate lazy plugin '\(bundleId)': failed the load gate: \(error.localizedDescription)")
                recordLazyActivationRejection(url: url, bundleId: bundleId, entry: entry, error: error)
                return
            }

            do {
                try PluginBundleLoader.load(bundle)
            } catch {
                Self.logger.error("Failed to load lazy bundle '\(bundleId)' at \(url.lastPathComponent): \(error.localizedDescription)")
                recordLazyActivationRejection(url: url, bundleId: bundleId, entry: entry, error: error)
                return
            }
        }

        guard let principalClass = bundle.principalClass as? any TableProPlugin.Type else {
            Self.logger.error("Lazy plugin '\(bundleId)' has no TableProPlugin principal class")
            return
        }

        validateCapabilityDeclarations(principalClass, pluginId: bundleId)

        if entry != nil {
            let instance = principalClass.init()
            registerCapabilities(instance, pluginId: bundleId)
        }

        activatedBundleIds.insert(bundleId)
        queryBuildingDriverCache.removeAll()
        Self.logger.info("Activated plugin '\(bundleId)' on demand")
    }

    private func recordLazyActivationRejection(url: URL, bundleId: String, entry: PluginEntry?, error: Error) {
        guard !rejectedPlugins.contains(where: { $0.url == url }) else { return }
        var providedDatabaseTypeIds: [String] = []
        if let entry {
            if let primaryTypeId = entry.databaseTypeId {
                providedDatabaseTypeIds.append(primaryTypeId)
            }
            providedDatabaseTypeIds.append(contentsOf: entry.additionalTypeIds)
        }
        rejectedPlugins.append(RejectedPlugin(
            url: url,
            bundleId: bundleId,
            registryId: Self.readRegistryMetadata(for: url)?.pluginId,
            name: entry?.name ?? bundleId,
            reason: error.localizedDescription,
            isOutdated: false,
            providedDatabaseTypeIds: providedDatabaseTypeIds
        ))
    }

    private struct ValidatedBundle: @unchecked Sendable {
        let url: URL
        let source: PluginSource
        let bundle: Bundle
    }

    nonisolated internal static let compatibleKits = minimumCompatiblePluginKitVersion...currentPluginKitVersion

    nonisolated internal static let registryChannel = UpdateChannel.plugins(ofAppVersion: Bundle.main.appVersion)

    nonisolated internal static func isCompatibleKit(_ kit: Int) -> Bool {
        compatibleKits.contains(kit)
    }

    // Bundle caches Info.plist per path, so a rejected plugin repaired in place still reports its old kit.
    // A built-in plugin skips the architecture check: it ships inside the app, built for the app's own arch.
    // kits is another app's range only for a build staged for the app update Sparkle downloaded.
    nonisolated internal static func validateBundleVersions(
        _ bundle: Bundle,
        source: PluginSource = .userInstalled,
        kits: ClosedRange<Int> = compatibleKits
    ) throws {
        let info = infoPlist(at: bundle.bundleURL)
        guard let version = info["TableProPluginKitVersion"] as? Int else {
            throw PluginError.pluginOutdated(
                pluginVersion: 0,
                requiredVersion: kits.upperBound
            )
        }
        if kits.contains(version) {
            guard source != .builtIn else { return }
            try validateArchitecture(at: bundle.bundleURL, info: info)
            return
        }
        if version > kits.upperBound {
            throw PluginError.incompatibleVersion(
                required: version,
                current: kits.upperBound
            )
        }
        throw PluginError.pluginOutdated(
            pluginVersion: version,
            requiredVersion: kits.upperBound
        )
    }

    // The process's architecture, not the hardware's: under Rosetta the app loads x86_64 plugins.
    nonisolated internal static var runningArchitecture: Int {
        #if arch(arm64)
        return NSBundleExecutableArchitectureARM64
        #else
        return NSBundleExecutableArchitectureX86_64
        #endif
    }

    // Read from the executable file, not through Bundle, which caches per path while a repair replaces the bundle there.
    // No executable, or a file that is not Mach-O, passes: the loader reports those when it loads the bundle.
    nonisolated internal static func validateArchitecture(
        at bundleURL: URL,
        info: [String: Any]? = nil,
        running: Int = runningArchitecture
    ) throws {
        guard let executable = (info ?? infoPlist(at: bundleURL))["CFBundleExecutable"] as? String,
              !executable.isEmpty else { return }
        let executableURL = bundleURL.appendingPathComponent("Contents/MacOS", isDirectory: true)
            .appendingPathComponent(executable, isDirectory: false)
        guard let architectures = CFBundleCopyExecutableArchitecturesForURL(executableURL as CFURL) as? [NSNumber],
              !architectures.isEmpty else { return }
        guard architectures.contains(where: { $0.intValue == running }) else {
            throw PluginError.missingArchitecture
        }
    }

    // A registry plugin built without this Mac's architecture is repaired like an outdated one; a sideloaded one cannot be.
    nonisolated internal static func isRepairableRejection(_ error: Error, registryId: String?) -> Bool {
        guard let pluginError = error as? PluginError else { return false }
        if pluginError.isOutdated { return true }
        if case .missingArchitecture = pluginError { return registryId != nil }
        return false
    }

    nonisolated private static func validateAndLoadBundle(
        at url: URL,
        source: PluginSource
    ) throws -> Bundle {
        guard let bundle = Bundle(url: url) else {
            throw PluginError.invalidBundle("Cannot create bundle from \(url.lastPathComponent)")
        }

        try validateBundleVersions(bundle, source: source)

        if source != .builtIn {
            try PluginCodeSignatureVerifier.verify(bundle: bundle)
        }

        try PluginBundleLoader.load(bundle)

        return bundle
    }

    nonisolated static func infoPlist(at url: URL) -> [String: Any] {
        let infoPlistURL = url.appendingPathComponent("Contents/Info.plist")
        guard let data = try? Data(contentsOf: infoPlistURL),
              let plist = try? PropertyListSerialization.propertyList(from: data, format: nil),
              let dictionary = plist as? [String: Any] else {
            return [:]
        }
        return dictionary
    }

    nonisolated static func bundleBuild(at url: URL) -> Int {
        (infoPlist(at: url)["CFBundleVersion"] as? String).flatMap { Int($0) } ?? 0
    }

    private struct EagerLoadFailure {
        let url: URL
        let reason: String
    }

    nonisolated private static func validateAndLoadBundles(
        _ pending: [(url: URL, source: PluginSource)]
    ) async -> (validated: [ValidatedBundle], failures: [EagerLoadFailure]) {
        var results: [ValidatedBundle] = []
        var failures: [EagerLoadFailure] = []
        for entry in pending {
            do {
                let bundle = try validateAndLoadBundle(at: entry.url, source: entry.source)
                results.append(ValidatedBundle(url: entry.url, source: entry.source, bundle: bundle))
            } catch {
                logger.error("Failed to load plugin at \(entry.url.lastPathComponent): \(error.localizedDescription)")
                failures.append(EagerLoadFailure(url: entry.url, reason: error.localizedDescription))
            }
        }
        return (results, failures)
    }

    private func recordEagerLoadFailures(_ failures: [EagerLoadFailure]) {
        for failure in failures where !rejectedPlugins.contains(where: { $0.url == failure.url }) {
            let bundle = Bundle(url: failure.url)
            let registryId = Self.readRegistryMetadata(for: failure.url)?.pluginId
            rejectedPlugins.append(RejectedPlugin(
                url: failure.url,
                bundleId: bundle?.bundleIdentifier,
                registryId: registryId,
                name: Self.rejectedDisplayName(at: failure.url),
                reason: failure.reason,
                isOutdated: false,
                providedDatabaseTypeIds: Self.databaseTypeIds(of: bundle, registryId: registryId)
            ))
        }
    }

    static func databaseTypeIds(
        of bundle: Bundle?,
        registryId: String?,
        manifest: RegistryManifest? = RegistryClient.shared.manifest
    ) -> [String] {
        let declared = bundle.flatMap { PluginManifest(bundle: $0)?.providedDatabaseTypeIds } ?? []
        guard declared.isEmpty, let registryId else { return declared }
        return manifest?.plugins.first { $0.id == registryId }?.databaseTypeIds ?? []
    }

    private func registerBundle(_ bundle: Bundle, url: URL, source: PluginSource) -> PluginEntry? {
        guard let principalClass = bundle.principalClass as? any TableProPlugin.Type else {
            Self.logger.error("Principal class does not conform to TableProPlugin: \(url.lastPathComponent)")
            return nil
        }

        let bundleId = bundle.bundleIdentifier ?? url.lastPathComponent

        let driverType = principalClass as? any DriverPlugin.Type
        let exportType = principalClass as? any ExportFormatPlugin.Type
        let importType = principalClass as? any ImportFormatPlugin.Type

        let version: String
        if let declared = Self.infoPlist(at: url)["CFBundleShortVersionString"] as? String {
            version = declared
        } else {
            Self.logger.warning("Plugin '\(bundleId)' missing CFBundleShortVersionString; defaulting to 0.0.0")
            version = "0.0.0"
        }
        let entry = PluginEntry(
            id: bundleId,
            bundle: bundle,
            url: url,
            source: source,
            name: principalClass.pluginName,
            version: version,
            build: Self.bundleBuild(at: url),
            pluginDescription: principalClass.pluginDescription,
            capabilities: principalClass.capabilities,
            databaseTypeId: driverType?.databaseTypeId,
            additionalTypeIds: driverType?.additionalDatabaseTypeIds ?? [],
            pluginIconName: driverType?.iconName ?? "puzzlepiece",
            defaultPort: driverType?.defaultPort,
            exportFormatId: exportType?.formatId,
            importFormatId: importType?.formatId
        )

        plugins.append(entry)
        validateCapabilityDeclarations(principalClass, pluginId: bundleId)
        registerCapabilities(principalClass.init(), pluginId: bundleId)

        Self.logger.info("Loaded plugin '\(entry.name)' v\(entry.version) [\(source == .builtIn ? "built-in" : "user")]")
        return entry
    }

    private func registerValidatedBundles(_ validated: [ValidatedBundle]) {
        for item in validated {
            _ = registerBundle(item.bundle, url: item.url, source: item.source)
        }
        queryBuildingDriverCache.removeAll()
    }

    private func discoverAllPlugins() {
        let fm = FileManager.default
        if !fm.fileExists(atPath: userPluginsDir.path) {
            do {
                try fm.createDirectory(at: userPluginsDir, withIntermediateDirectories: true)
            } catch {
                Self.logger.error("Failed to create user plugins directory: \(error.localizedDescription)")
            }
        }

        var candidates: [PluginCandidate] = []
        if let builtInDir = builtInPluginsURL {
            candidates += Self.collectCandidates(in: builtInDir, source: .builtIn)
        }
        candidates += Self.collectCandidates(in: userPluginsDir, source: .userInstalled)
        candidates = pruneCompiledDriverCopies(from: candidates)

        let winners = Self.selectWinners(candidates: candidates)
        pruneOutdatedUserCopies(candidates: candidates, winners: winners)

        for winner in winners.values {
            do {
                try discoverPlugin(at: winner.url, source: winner.source)
            } catch {
                Self.logger.error("Failed to discover plugin at \(winner.url.lastPathComponent): \(error.localizedDescription)")
                if winner.source == .userInstalled {
                    let bundle = Bundle(url: winner.url)
                    let registryId = Self.readRegistryMetadata(for: winner.url)?.pluginId
                    rejectedPlugins.append(RejectedPlugin(
                        url: winner.url,
                        bundleId: bundle?.bundleIdentifier,
                        registryId: registryId,
                        name: Self.rejectedDisplayName(at: winner.url),
                        reason: error.localizedDescription,
                        isOutdated: Self.isRepairableRejection(error, registryId: registryId),
                        providedDatabaseTypeIds: Self.databaseTypeIds(of: bundle, registryId: registryId)
                    ))
                }
            }
        }

        Self.logger.info("Discovered \(self.pendingPluginURLs.count) plugin(s), will load on first use")
    }

    internal struct PluginCandidate {
        let url: URL
        let source: PluginSource
        let bundleId: String
        let build: Int
    }

    nonisolated private static func collectCandidates(
        in directory: URL,
        source: PluginSource
    ) -> [PluginCandidate] {
        let fm = FileManager.default
        guard let contents = try? fm.contentsOfDirectory(
            at: directory,
            includingPropertiesForKeys: nil,
            options: [.skipsHiddenFiles]
        ) else {
            return []
        }

        var results: [PluginCandidate] = []
        for itemURL in contents where itemURL.pathExtension == "tableplugin" {
            guard let bundle = Bundle(url: itemURL),
                  let bundleId = bundle.bundleIdentifier
            else { continue }
            results.append(PluginCandidate(
                url: itemURL,
                source: source,
                bundleId: bundleId,
                build: bundleBuild(at: itemURL)
            ))
        }
        return results
    }

    nonisolated internal static func selectWinners(
        candidates: [PluginCandidate]
    ) -> [String: PluginCandidate] {
        var winners: [String: PluginCandidate] = [:]
        for candidate in candidates {
            guard let existing = winners[candidate.bundleId] else {
                winners[candidate.bundleId] = candidate
                continue
            }
            let candidateWins = candidate.build > existing.build
                || (candidate.build == existing.build && candidate.source == .builtIn)
            if candidateWins {
                winners[candidate.bundleId] = candidate
            }
        }
        return winners
    }

    // The app no longer loads these at any build, so a copy it can't delete is skipped all the same.
    private func pruneCompiledDriverCopies(from candidates: [PluginCandidate]) -> [PluginCandidate] {
        candidates.filter { candidate in
            guard isCompiledDriver(candidate.bundleId) else { return true }
            if candidate.source == .userInstalled {
                removeUserCopy(candidate, reason: "the driver is built into the app")
            }
            return false
        }
    }

    private func removeUserCopy(_ candidate: PluginCandidate, reason: String) {
        do {
            try FileManager.default.removeItem(at: candidate.url)
            Self.removeRegistryMetadataFile(for: candidate.url)
            Self.logger.info("Pruned user-installed '\(candidate.bundleId)' build \(candidate.build) (\(reason))")
        } catch {
            Self.logger.warning(
                "Failed to prune user copy '\(candidate.bundleId)' at \(candidate.url.lastPathComponent): \(error.localizedDescription)"
            )
        }
    }

    private func pruneOutdatedUserCopies(
        candidates: [PluginCandidate],
        winners: [String: PluginCandidate]
    ) {
        for candidate in candidates where candidate.source == .userInstalled {
            guard let winner = winners[candidate.bundleId], winner.url != candidate.url else { continue }
            let age = candidate.build == winner.build ? "equal build" : "older build"
            let owner = winner.source == .builtIn ? "built-in" : "winning"
            removeUserCopy(candidate, reason: "\(age); \(owner) build \(winner.build) takes precedence")
        }
    }

    nonisolated private static func removeRegistryMetadataFile(for pluginURL: URL) {
        let url = metadataURL(for: pluginURL)
        do {
            try FileManager.default.removeItem(at: url)
        } catch CocoaError.fileNoSuchFile {
            return
        } catch {
            logger.warning("Failed to remove metadata sidecar at \(url.lastPathComponent): \(error.localizedDescription)")
        }
    }

    private func discoverPlugin(at url: URL, source: PluginSource) throws {
        guard let bundle = Bundle(url: url) else {
            throw PluginError.invalidBundle("Cannot create bundle from \(url.lastPathComponent)")
        }

        try Self.validateBundleVersions(bundle, source: source)

        // Discovery loads no code; the signature is checked at load and by sweepPluginSignatures().
        if source == .userInstalled {
            pendingSignatureChecks.append(url)
        }

        pendingPluginURLs.append((url: url, source: source))
    }

    @discardableResult
    func loadPluginAsync(at url: URL, source: PluginSource) async throws -> PluginEntry {
        let loaded = try await Self.validateAndLoadBundleAsync(at: url, source: source)

        guard let entry = registerBundle(loaded, url: url, source: source) else {
            throw PluginError.invalidBundle("Principal class does not conform to TableProPlugin")
        }

        return entry
    }

    nonisolated private static func validateAndLoadBundleAsync(
        at url: URL,
        source: PluginSource
    ) async throws -> Bundle {
        try await Task.detached(priority: .userInitiated) {
            try Self.validateAndLoadBundle(at: url, source: source)
        }.value
    }

    func diagnose(error: Error, for type: DatabaseType) -> PluginDiagnostic? {
        guard let driver = driverPlugins[type.pluginTypeId] else { return nil }
        guard let provider = driver as? PluginDiagnosticProvider else { return nil }
        return provider.diagnose(error: error)
    }

    func defaultSortHint(for type: DatabaseType, table: String) -> DefaultSortHint {
        guard let driver = driverPlugins[type.pluginTypeId] else { return .useAppDefault }
        guard let provider = driver as? PluginDefaultSortProvider else { return .useAppDefault }
        return provider.defaultSortHint(forTable: table)
    }

    func browseFilterDescriptor(for type: DatabaseType) -> BrowseFilterDescriptor? {
        guard let driver = driverPlugins[type.pluginTypeId] else { return nil }
        guard let provider = driver as? PluginBrowseFilterProvider else { return nil }
        return provider.browseFilterDescriptor
    }

    func unregisterCapabilities(pluginId: String) {
        pluginInstances.removeValue(forKey: pluginId)

        guard let entry = plugins.first(where: { $0.id == pluginId }) else { return }

        if let typeId = entry.databaseTypeId {
            PluginMetadataRegistry.shared.unregister(typeId: typeId)
            for additionalId in entry.additionalTypeIds {
                PluginMetadataRegistry.shared.unregister(typeId: additionalId)
            }

            let allTypeIds = Set([typeId] + entry.additionalTypeIds)
            driverPlugins = driverPlugins.filter { key, _ in
                !allTypeIds.contains(key)
            }
            queryBuildingDriverCache.removeAll()
        }

        if let formatId = entry.exportFormatId {
            exportPlugins.removeValue(forKey: formatId)
        }
        if let formatId = entry.importFormatId {
            importPlugins.removeValue(forKey: formatId)
        }
    }
}
