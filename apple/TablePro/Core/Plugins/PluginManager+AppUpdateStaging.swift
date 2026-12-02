import Foundation
import os

// The new app applies staged builds before it loads any plugin; one not staged here is left to its update pass.
extension PluginManager {
    func stagePluginsForAppUpdate(
        _ appUpdate: PreparedAppUpdate,
        registryClient: @autoclosure () -> RegistryClient = RegistryClient.shared,
        systemVersion: OperatingSystemVersion = ProcessInfo.processInfo.operatingSystemVersion
    ) async {
        guard isUpdatingEnabled else { return }
        await waitForInitialLoad()
        let targets = appUpdateStagingTargets(appBuild: appUpdate.build)
        guard !targets.isEmpty, !Task.isCancelled else { return }
        guard let manifest = await registryClient().fetch(policy: .mustBeCurrent) else {
            Self.logger.warning("No plugins staged for build \(appUpdate.build): the plugin manifest is unavailable")
            return
        }
        let pending = Self.appUpdateStagings(
            installed: targets,
            manifest: manifest,
            appUpdate: appUpdate,
            systemVersion: systemVersion
        )
        for update in pending {
            guard !Task.isCancelled else { return }
            do {
                try await stageForAppUpdate(update)
                Self.logger.info("Staged build \(update.release.build) of '\(update.target.pluginId, privacy: .public)' for the app update")
            } catch {
                Self.logger.warning(
                    "'\(update.target.pluginId, privacy: .public)' not staged for the app update: \(error.publicLogShape, privacy: .public)"
                )
            }
        }
    }

    func appUpdateStagingTargets(appBuild: Int) -> [RegistryUpdateTarget] {
        plugins.compactMap { entry in
            guard entry.source == .userInstalled,
                  installedBuild(of: entry) < appBuild,
                  Self.readRegistryMetadata(for: entry.url)?.pluginId == entry.id else { return nil }
            return RegistryUpdateTarget(pluginId: entry.id, build: entry.build, rejectedURL: nil)
        }
    }

    // Only the build the new app ships with: its kit is the new app's, and a lower build would stay a target of the
    // new app's pass.
    nonisolated static func appUpdateStagings(
        installed: [RegistryUpdateTarget],
        manifest: RegistryManifest,
        appUpdate: PreparedAppUpdate,
        systemVersion: OperatingSystemVersion
    ) -> [PendingRegistryUpdate] {
        installed.compactMap { target in
            guard target.build < appUpdate.build,
                  let plugin = manifest.plugins.first(where: { $0.id == target.pluginId }),
                  let release = plugin.releases.first(where: { release in
                      release.build == appUpdate.build
                          && appUpdate.pluginChannel.accepts(release.channel)
                          && release.runs(on: systemVersion)
                  }) else { return nil }
            return PendingRegistryUpdate(target: target, plugin: plugin, release: release)
        }
    }

    // Not on the install tracker, which notifies a failed update: here the new app's pass is the fallback.
    private func stageForAppUpdate(_ update: PendingRegistryUpdate) async throws {
        guard let existing = plugins.first(where: { $0.id == update.target.pluginId }),
              existing.source == .userInstalled,
              existing.build == update.target.build else {
            throw PluginError.notFound
        }
        try reserveInstall(of: existing.id)
        defer { installsInFlight.remove(existing.id) }
        // A file opened while the manifest loaded may have staged a build of its own and dropped the sidecar.
        guard Self.readRegistryMetadata(for: existing.url)?.pluginId == existing.id,
              installedBuild(of: existing) < update.release.build else {
            throw PluginError.installFailed(String(localized: "The downloaded plugin is not newer than the installed one."))
        }
        let kit = update.release.pluginKit
        let stagedURL = try await registryInstaller.stage(
            update.plugin,
            release: update.release,
            pluginId: existing.id,
            bundleName: existing.url.lastPathComponent,
            kits: kit...kit,
            into: userPluginsDir,
            progress: { _ in }
        )
        try recordStagedUpdate(at: stagedURL, replacing: existing)
    }

    // Otherwise Relaunch to Update would offer builds this app drops at launch.
    func dropStagedUpdatesThisAppCannotLoad() {
        var dropped = false
        for pluginId in stagedPluginIds.sorted() where !Self.stagedUpdateLoads(pluginId: pluginId, in: userPluginsDir) {
            removeStagedUpdate(pluginId: pluginId)
            dropped = true
            Self.logger.info("Dropped the staged build of '\(pluginId, privacy: .public)' made for an app update that will not install")
        }
        if dropped {
            scheduleRegistryUpdatePass()
        }
    }

    nonisolated static func stagedUpdateLoads(pluginId: String, in userPluginsDir: URL) -> Bool {
        let directory = PluginInstaller.stagedUpdateDirectory(for: pluginId, in: userPluginsDir)
        guard let bundleURL = try? PluginInstaller.findBundle(in: directory),
              let bundle = Bundle(url: bundleURL) else { return false }
        return (try? validateBundleVersions(bundle)) != nil
    }
}
