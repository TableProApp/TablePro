import Combine
import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

@discardableResult
private func writePluginBundle(at url: URL, bundleId: String, build: Int, kit: Int) throws -> URL {
    let contents = url.appendingPathComponent("Contents", isDirectory: true)
    try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
    let info: [String: Any] = [
        "CFBundleIdentifier": bundleId,
        "CFBundleShortVersionString": "1.0",
        "CFBundleVersion": String(build),
        "TableProPluginKitVersion": kit
    ]
    let data = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
    try data.write(to: contents.appendingPathComponent("Info.plist"))
    return url
}

// Stands in for the signed download: writes the build and kit the release names, then stages it as the installer does.
private actor RecordingStageInstaller: RegistryPluginInstalling {
    private(set) var stagedKits: [String: ClosedRange<Int>] = [:]
    private let failingIds: Set<String>
    private let gate: AsyncGate?

    init(failingIds: Set<String> = [], gate: AsyncGate? = nil) {
        self.failingIds = failingIds
        self.gate = gate
    }

    func install(
        _ registryPlugin: RegistryPlugin,
        release: RegistryRelease,
        into userPluginsDir: URL,
        progress: @escaping @Sendable (Double) async -> Void
    ) async throws -> URL {
        throw PluginError.downloadFailed("Only staging is expected")
    }

    func stage(
        _ registryPlugin: RegistryPlugin,
        release: RegistryRelease,
        pluginId: String,
        bundleName: String,
        kits: ClosedRange<Int>,
        into userPluginsDir: URL,
        progress: @escaping @Sendable (Double) async -> Void
    ) async throws -> URL {
        stagedKits[registryPlugin.id] = kits
        await gate?.wait()
        guard !failingIds.contains(registryPlugin.id) else { throw PluginError.downloadFailed("HTTP 503") }
        let download = try writePluginBundle(
            at: userPluginsDir.deletingLastPathComponent()
                .appendingPathComponent("Download-\(UUID().uuidString)", isDirectory: true)
                .appendingPathComponent(bundleName, isDirectory: true),
            bundleId: registryPlugin.id,
            build: release.build,
            kit: release.pluginKit
        )
        return try PluginInstaller.stage(
            bundleAt: download,
            pluginId: pluginId,
            bundleName: bundleName,
            userPluginsDir: userPluginsDir
        )
    }
}

@MainActor
struct AppUpdatePluginStagingTests {
    private let registryDefaults: EphemeralDefaults
    private let runningBuild = Bundle.main.buildNumber
    private let nextKit = PluginManager.currentPluginKitVersion + 1
    private let systemVersion = OperatingSystemVersion(majorVersion: 26, minorVersion: 0, patchVersion: 0)
    private let appUpdate: PreparedAppUpdate

    init() throws {
        registryDefaults = try EphemeralDefaults()
        appUpdate = try #require(PreparedAppUpdate(sparkleVersion: String(runningBuild + 20), displayVersion: "0.90.0"))
    }

    private var installedBuild: Int { runningBuild + 10 }

    private struct Fixture {
        let manager: PluginManager
        let tracker: PluginInstallTracker
        let pluginsDir: URL
        let root: URL
    }

    private func makeFixture(
        installer: any RegistryPluginInstalling,
        isUpdatingEnabled: Bool = true
    ) throws -> Fixture {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("AppUpdatePluginStagingTests-\(UUID().uuidString)", isDirectory: true)
        let pluginsDir = root.appendingPathComponent("Plugins", isDirectory: true)
        try FileManager.default.createDirectory(at: pluginsDir, withIntermediateDirectories: true)
        let tracker = PluginInstallTracker(clock: ManualClock())
        let manager = PluginManager(
            builtInPluginsURL: nil,
            userPluginsDir: pluginsDir,
            registryInstaller: installer,
            installTracker: tracker,
            isUpdatingEnabled: isUpdatingEnabled
        )
        return Fixture(manager: manager, tracker: tracker, pluginsDir: pluginsDir, root: root)
    }

    private func makeEntry(
        id: String,
        in pluginsDir: URL,
        build: Int,
        source: PluginSource = .userInstalled
    ) -> PluginEntry {
        PluginEntry(
            id: id,
            bundle: Bundle.main,
            url: pluginsDir.appendingPathComponent("\(id).tableplugin", isDirectory: true),
            source: source,
            name: id,
            version: "1.0",
            build: build,
            pluginDescription: "",
            capabilities: [.databaseDriver],
            databaseTypeId: nil,
            additionalTypeIds: [],
            pluginIconName: "puzzlepiece",
            defaultPort: nil,
            exportFormatId: nil,
            importFormatId: nil
        )
    }

    @discardableResult
    private func install(_ ids: [String], at build: Int, in fixture: Fixture) -> [PluginEntry] {
        let entries = ids.map { makeEntry(id: $0, in: fixture.pluginsDir, build: build) }
        for entry in entries {
            fixture.manager.saveRegistryMetadata(pluginId: entry.id, pluginURL: entry.url)
        }
        fixture.manager.plugins = entries
        return entries
    }

    private func makeRelease(
        build: Int,
        kit: Int = PluginManager.currentPluginKitVersion,
        channel: String = "stable",
        minimumSystemVersion: String = "13.0"
    ) -> RegistryRelease {
        RegistryRelease(
            version: "0.90.0",
            build: build,
            channel: channel,
            pluginKit: kit,
            minimumSystemVersion: minimumSystemVersion,
            url: "https://x",
            sha256: "deadbeef"
        )
    }

    private func makeManifest(_ releasesById: [String: [RegistryRelease]]) -> RegistryManifest {
        RegistryManifest(
            schemaVersion: RegistryManifest.supportedSchemaVersion,
            plugins: releasesById.map { id, releases in
                RegistryPlugin(id: id, name: id, databaseTypeIds: [], exportFormatIds: [], releases: releases)
            }
        )
    }

    private func stagings(
        _ targets: [RegistryUpdateTarget],
        in manifest: RegistryManifest,
        for update: PreparedAppUpdate? = nil
    ) -> [PendingRegistryUpdate] {
        PluginManager.appUpdateStagings(
            installed: targets,
            manifest: manifest,
            appUpdate: update ?? appUpdate,
            systemVersion: systemVersion
        )
    }

    private func target(_ id: String, build: Int? = nil) -> RegistryUpdateTarget {
        RegistryUpdateTarget(pluginId: id, build: build ?? installedBuild, rejectedURL: nil)
    }

    // Each plugin lists one release at the given build and kit; a missing kit serves an unsigned manifest.
    private func makeRegistryClient(serving builds: [String: (build: Int, kit: Int)]?) throws -> RegistryClient {
        let manifestURL = try #require(URL(string: "https://registry.invalid/\(UUID().uuidString)/plugins/v3.json"))
        if let builds {
            let plugins = builds.map { id, release in
                """
                {"id": "\(id)", "name": "\(id)", "databaseTypeIds": [], "exportFormatIds": [], "releases": [{
                    "version": "0.90.0", "build": \(release.build), "channel": "stable", "pluginKit": \(release.kit),
                    "minimumSystemVersion": "13.0", "url": "https://x", "sha256": "deadbeef"
                }]}
                """
            }
            try RegistryStubProtocol.enqueueSigned(
                [(200, SignedRegistryManifest.manifest(plugins: plugins))],
                at: manifestURL
            )
        }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [RegistryStubProtocol.self]
        return SignedRegistryManifest.client(
            manifestURL: manifestURL,
            session: URLSession(configuration: configuration),
            defaults: registryDefaults.defaults
        )
    }

    private func stagedBuild(of entry: PluginEntry, in fixture: Fixture) -> Int {
        PluginManager.bundleBuild(
            at: PluginInstaller.stagedUpdateDirectory(for: entry.id, in: fixture.pluginsDir)
                .appendingPathComponent(entry.url.lastPathComponent, isDirectory: true)
        )
    }

    // MARK: - The prepared update

    @Test("Sparkle's version is the new app's build, and a prerelease takes beta plugins")
    func preparedUpdateReadsTheAppcastItem() {
        let stable = PreparedAppUpdate(sparkleVersion: "900000", displayVersion: "0.90.0")
        let beta = PreparedAppUpdate(sparkleVersion: "900001", displayVersion: "0.90.0-beta.2")

        #expect(stable?.build == 900_000)
        #expect(stable?.pluginChannel == .stable)
        #expect(beta?.build == 900_001)
        #expect(beta?.pluginChannel == .beta)
        #expect(PreparedAppUpdate(sparkleVersion: "0.90.0", displayVersion: "0.90.0") == nil)
        #expect(PreparedAppUpdate(sparkleVersion: "0", displayVersion: "0.90.0") == nil)
    }

    // MARK: - The staging decision

    @Test("A plugin takes the release at the new app's build, not the newest one this app can load")
    func takesTheReleaseOfTheNewBuild() {
        let manifest = makeManifest([
            "com.example.driver": [
                makeRelease(build: appUpdate.build, kit: nextKit),
                makeRelease(build: appUpdate.build - 5),
                makeRelease(build: appUpdate.build + 5, kit: nextKit)
            ]
        ])

        let releases = stagings([target("com.example.driver")], in: manifest).map { $0.release }

        #expect(releases.map { $0.build } == [appUpdate.build])
        #expect(releases.first?.pluginKit == nextKit)
    }

    @Test("A plugin with no release at the new build, or already at it, is left to the new app's pass")
    func skipsWhatTheNewAppsPassHandles() {
        let manifest = makeManifest([
            "com.example.missing": [makeRelease(build: appUpdate.build - 5)],
            "com.example.current": [makeRelease(build: appUpdate.build)],
            "com.example.absent.elsewhere": [makeRelease(build: appUpdate.build)]
        ])
        let targets = [
            target("com.example.missing"),
            target("com.example.current", build: appUpdate.build),
            target("com.example.unlisted")
        ]

        #expect(stagings(targets, in: manifest).isEmpty)
    }

    @Test("A beta app update takes the beta release at its build; a stable one never does")
    func channelFollowsTheNewAppVersion() throws {
        let beta = try #require(PreparedAppUpdate(sparkleVersion: String(appUpdate.build), displayVersion: "0.90.0-beta.1"))
        let manifest = makeManifest(["com.example.driver": [makeRelease(build: appUpdate.build, channel: "beta")]])

        #expect(stagings([target("com.example.driver")], in: manifest, for: beta).count == 1)
        #expect(stagings([target("com.example.driver")], in: manifest).isEmpty)
    }

    @Test("A release that needs a newer macOS than this Mac runs is not staged")
    func skipsAReleaseThisMacCannotRun() {
        let manifest = makeManifest([
            "com.example.driver": [makeRelease(build: appUpdate.build, minimumSystemVersion: "27.0")]
        ])

        #expect(stagings([target("com.example.driver")], in: manifest).isEmpty)
    }

    @Test("Only registry plugins below the new build count, a staged build included")
    func targetsAreRegistryPluginsBelowTheNewBuild() throws {
        let fixture = try makeFixture(installer: RecordingStageInstaller())
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let manager = fixture.manager
        let registry = makeEntry(id: "com.example.registry", in: fixture.pluginsDir, build: installedBuild)
        let sideloaded = makeEntry(id: "com.example.sideloaded", in: fixture.pluginsDir, build: installedBuild)
        let builtIn = makeEntry(id: "com.example.builtin", in: fixture.pluginsDir, build: installedBuild, source: .builtIn)
        let current = makeEntry(id: "com.example.current", in: fixture.pluginsDir, build: appUpdate.build)
        let stagedAtBuild = makeEntry(id: "com.example.staged", in: fixture.pluginsDir, build: installedBuild)
        for entry in [registry, builtIn, current, stagedAtBuild] {
            manager.saveRegistryMetadata(pluginId: entry.id, pluginURL: entry.url)
        }
        try PluginInstaller.stage(
            bundleAt: writePluginBundle(
                at: fixture.root.appendingPathComponent("Download/\(stagedAtBuild.url.lastPathComponent)", isDirectory: true),
                bundleId: stagedAtBuild.id,
                build: appUpdate.build,
                kit: nextKit
            ),
            pluginId: stagedAtBuild.id,
            bundleName: stagedAtBuild.url.lastPathComponent,
            userPluginsDir: fixture.pluginsDir
        )
        manager.plugins = [registry, sideloaded, builtIn, current, stagedAtBuild]

        #expect(manager.appUpdateStagingTargets(appBuild: appUpdate.build) == [target(registry.id)])
    }

    // MARK: - Staging

    @Test("Each registry plugin is staged at the new build with that release's kit, shown as part of the update")
    func stagesTheNewBuildOfEachPlugin() async throws {
        let installer = RecordingStageInstaller()
        let fixture = try makeFixture(installer: installer)
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let entries = install(["com.example.first", "com.example.second"], at: installedBuild, in: fixture)
        let client = try makeRegistryClient(serving: [
            "com.example.first": (appUpdate.build, nextKit),
            "com.example.second": (appUpdate.build, nextKit)
        ])

        await fixture.manager.stagePluginsForAppUpdate(appUpdate, registryClient: client, systemVersion: systemVersion)

        let ids = Set(entries.map { $0.id })
        #expect(fixture.manager.stagedPluginIds == ids)
        for entry in entries {
            #expect(stagedBuild(of: entry, in: fixture) == appUpdate.build)
        }
        let kits = await installer.stagedKits
        #expect(kits == ["com.example.first": nextKit...nextKit, "com.example.second": nextKit...nextKit])
        #expect(fixture.tracker.entries.isEmpty)
    }

    @Test("The next launch loads the staged build, so its update pass finds nothing to stage")
    func stagedBuildIsAppliedAtLaunch() async throws {
        let fixture = try makeFixture(installer: RecordingStageInstaller())
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let entry = try #require(install(["com.example.driver"], at: installedBuild, in: fixture).first)
        try writePluginBundle(at: entry.url, bundleId: entry.id, build: installedBuild, kit: PluginManager.currentPluginKitVersion)
        let client = try makeRegistryClient(serving: [entry.id: (appUpdate.build, PluginManager.currentPluginKitVersion)])

        await fixture.manager.stagePluginsForAppUpdate(appUpdate, registryClient: client, systemVersion: systemVersion)
        PluginManager.applyStagedUpdates(in: fixture.pluginsDir)

        let launchedBuild = PluginManager.bundleBuild(at: entry.url)
        fixture.manager.stagedPluginIds = []
        fixture.manager.plugins = [makeEntry(id: entry.id, in: fixture.pluginsDir, build: launchedBuild)]

        #expect(launchedBuild == appUpdate.build)
        #expect(PluginManager.readRegistryMetadata(for: entry.url)?.pluginId == entry.id)
        #expect(fixture.manager.registryUpdateTargets(appBuild: appUpdate.build).isEmpty)
    }

    @Test("A failed download leaves that plugin to the new app's pass and stages the rest, with nothing on the tracker")
    func failedDownloadStagesTheRest() async throws {
        let installer = RecordingStageInstaller(failingIds: ["com.example.first"])
        let fixture = try makeFixture(installer: installer)
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        install(["com.example.first", "com.example.second"], at: installedBuild, in: fixture)
        let client = try makeRegistryClient(serving: [
            "com.example.first": (appUpdate.build, nextKit),
            "com.example.second": (appUpdate.build, nextKit)
        ])

        await fixture.manager.stagePluginsForAppUpdate(appUpdate, registryClient: client, systemVersion: systemVersion)

        #expect(fixture.manager.stagedPluginIds == ["com.example.second"])
        #expect(fixture.tracker.entries.isEmpty)
        #expect(fixture.manager.installsInFlight.isEmpty)
    }

    @Test("A newer file opened while another plugin downloads keeps its own staged build")
    func fileOpenedDuringStagingIsKept() async throws {
        let gate = AsyncGate()
        let installer = RecordingStageInstaller(gate: gate)
        let fixture = try makeFixture(installer: installer)
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let entries = install(["com.example.first", "com.example.second"], at: installedBuild, in: fixture)
        let second = entries[1]
        let client = try makeRegistryClient(serving: [
            "com.example.first": (appUpdate.build, nextKit),
            "com.example.second": (appUpdate.build, nextKit)
        ])

        let staging = Task {
            await fixture.manager.stagePluginsForAppUpdate(appUpdate, registryClient: client, systemVersion: systemVersion)
        }
        await gate.arrived(1)
        let file = try writePluginBundle(
            at: fixture.root.appendingPathComponent("File/\(second.url.lastPathComponent)", isDirectory: true),
            bundleId: second.id,
            build: appUpdate.build + 1,
            kit: PluginManager.currentPluginKitVersion
        )
        _ = try fixture.manager.stageForNextLaunch(bundleAt: file, replacing: second, appBuild: runningBuild)
        await gate.open()
        await staging.value

        #expect(stagedBuild(of: second, in: fixture) == appUpdate.build + 1)
        let stagedIds = await installer.stagedKits.keys.sorted()
        #expect(stagedIds == ["com.example.first"])
    }

    @Test("Without a manifest nothing is staged and nothing is downloaded")
    func noManifestStagesNothing() async throws {
        let installer = RecordingStageInstaller()
        let fixture = try makeFixture(installer: installer)
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        install(["com.example.driver"], at: installedBuild, in: fixture)
        let client = try makeRegistryClient(serving: nil)

        await fixture.manager.stagePluginsForAppUpdate(appUpdate, registryClient: client, systemVersion: systemVersion)

        #expect(fixture.manager.stagedPluginIds.isEmpty)
        let kits = await installer.stagedKits
        #expect(kits.isEmpty)
    }

    @Test("Where updating is off nothing is staged and the registry is never asked")
    func updatingOffStagesNothing() async throws {
        let installer = RecordingStageInstaller()
        let fixture = try makeFixture(installer: installer, isUpdatingEnabled: false)
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        install(["com.example.driver"], at: installedBuild, in: fixture)
        let client = try makeRegistryClient(serving: ["com.example.driver": (appUpdate.build, nextKit)])
        var resolutions = 0
        func resolve() -> RegistryClient {
            resolutions += 1
            return client
        }

        await fixture.manager.stagePluginsForAppUpdate(appUpdate, registryClient: resolve(), systemVersion: systemVersion)

        #expect(fixture.manager.stagedPluginIds.isEmpty)
        #expect(resolutions == 0)
    }

    // MARK: - Following Sparkle

    @Test("The update Sparkle prepared stages plugins; Sparkle giving it up drops the builds this app cannot load")
    func followsThePreparedUpdate() async throws {
        let fixture = try makeFixture(installer: RecordingStageInstaller())
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        install(["com.example.newkit", "com.example.samekit"], at: installedBuild, in: fixture)
        let client = try makeRegistryClient(serving: [
            "com.example.newkit": (appUpdate.build, nextKit),
            "com.example.samekit": (appUpdate.build, PluginManager.currentPluginKitVersion)
        ])
        let stager = AppUpdatePluginStager(manager: fixture.manager, registryClient: { client })
        let prepared = CurrentValueSubject<PreparedAppUpdate?, Never>(nil)
        stager.follow(prepared.eraseToAnyPublisher())

        prepared.send(appUpdate)
        await stager.work?.value
        #expect(fixture.manager.stagedPluginIds == ["com.example.newkit", "com.example.samekit"])

        prepared.send(nil)
        await stager.work?.value
        await fixture.manager.registryUpdateTask?.value
        #expect(fixture.manager.stagedPluginIds == ["com.example.samekit"])
        let dropped = PluginInstaller.stagedUpdateDirectory(for: "com.example.newkit", in: fixture.pluginsDir)
        #expect(!FileManager.default.fileExists(atPath: dropped.path))
    }

    @Test("A repeat of the same prepared update stages nothing again")
    func repeatedUpdateRunsOnce() async throws {
        let installer = RecordingStageInstaller()
        let fixture = try makeFixture(installer: installer)
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        install(["com.example.driver"], at: installedBuild, in: fixture)
        let client = try makeRegistryClient(serving: ["com.example.driver": (appUpdate.build, nextKit)])
        let stager = AppUpdatePluginStager(manager: fixture.manager, registryClient: { client })
        let prepared = PassthroughSubject<PreparedAppUpdate?, Never>()
        stager.follow(prepared.eraseToAnyPublisher())

        prepared.send(appUpdate)
        let first = stager.work
        await first?.value
        prepared.send(appUpdate)

        #expect(stager.work == first)
        #expect(fixture.manager.stagedPluginIds == ["com.example.driver"])
    }

    @Test("Sparkle giving up an update before any was prepared starts nothing")
    func abortBeforeAnyUpdateStartsNothing() throws {
        let fixture = try makeFixture(installer: RecordingStageInstaller())
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let stager = AppUpdatePluginStager(manager: fixture.manager, registryClient: { RegistryClient.shared })
        let prepared = CurrentValueSubject<PreparedAppUpdate?, Never>(nil)

        stager.follow(prepared.eraseToAnyPublisher())
        prepared.send(nil)

        #expect(stager.work == nil)
    }
}
