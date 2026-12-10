import Combine
import Foundation
import os
import Sparkle

@MainActor
final class SoftwareUpdater: ObservableObject {
    static let shared = SoftwareUpdater()

    // A Debug build shares the installed app's defaults and plugin folder, and Sparkle would replace it with a release.
    #if DEBUG
    nonisolated static let isUpdatingEnabled = false
    #else
    nonisolated static let isUpdatingEnabled = true
    #endif

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "SoftwareUpdater")

    // Sparkle keeps its switches and last check time in the main bundle's standard defaults (SUHost, Sparkle 2.10.0) and
    // takes no other domain at run time, so an isolated store builds no Sparkle and keeps the same keys in its own suite.
    private let controller: SPUStandardUpdaterController?
    // Retained here because `SPUStandardUpdaterController` holds both delegates weakly.
    private let delegate = SoftwareUpdaterDelegate()
    private let defaults: UserDefaults
    private let infoDictionary: [String: Any]
    private var observations: [NSKeyValueObservation] = []
    private var hasStarted = false
    private var installOnQuitNow: (() -> Void)?

    @Published private(set) var phase: AppUpdatePhase = .idle
    @Published private(set) var preparedUpdate: PreparedAppUpdate?
    @Published private(set) var canCheckForUpdates = false
    @Published private(set) var automaticallyChecksForUpdates = true
    @Published private(set) var automaticallyDownloadsUpdates = true
    @Published private(set) var allowsAutomaticUpdates = true
    @Published private(set) var updateCheckInterval: TimeInterval = 0
    @Published private(set) var lastUpdateCheckDate: Date?
    @Published private(set) var channel: UpdateChannel = .stable

    private convenience init() {
        let environment = AppStorageEnvironment.shared
        self.init(
            usesSparkle: environment.isProductionStore,
            defaults: environment.defaults,
            infoDictionary: Bundle.main.infoDictionary ?? [:],
            seededPhase: UITestLaunchEnvironment.updatePhase
        )
    }

    internal init(
        usesSparkle: Bool,
        defaults: UserDefaults,
        infoDictionary: [String: Any],
        seededPhase: AppUpdatePhase? = nil
    ) {
        self.defaults = defaults
        self.infoDictionary = infoDictionary
        controller = usesSparkle
            ? SPUStandardUpdaterController(startingUpdater: false, updaterDelegate: delegate, userDriverDelegate: delegate)
            : nil
        if let seededPhase, !usesSparkle {
            phase = seededPhase
        }
        delegate.owner = self
        observeUpdater()
        refreshFromUpdater()
    }

    // Started by AppDelegate at launch: a restored session with analytics off builds nothing that reads `shared`.
    func start() {
        guard Self.isUpdatingEnabled, let controller, !hasStarted else { return }
        hasStarted = true
        controller.startUpdater()
        refreshFromUpdater()
    }

    private var updater: SPUUpdater? {
        controller?.updater
    }

    // Brings a deferred update forward in Sparkle's own window, or starts a check when none is waiting.
    func checkForUpdates() {
        controller?.checkForUpdates(nil)
    }

    // Sparkle quits through the normal terminate path; a quit the user cancels leaves the handler usable again.
    func installAndRelaunch() -> Bool {
        guard let installOnQuitNow else { return false }
        installOnQuitNow()
        return true
    }

    func setAutomaticallyChecksForUpdates(_ enabled: Bool) {
        if let updater {
            updater.automaticallyChecksForUpdates = enabled
        } else {
            defaults.set(enabled, forKey: SparkleUpdatePreferences.automaticChecksKey)
        }
        refreshFromUpdater()
    }

    func setAutomaticallyDownloadsUpdates(_ enabled: Bool) {
        if let updater {
            updater.automaticallyDownloadsUpdates = enabled
        } else if allowsAutomaticUpdates {
            defaults.set(enabled, forKey: SparkleUpdatePreferences.automaticallyUpdateKey)
        }
        refreshFromUpdater()
    }

    func setChannel(_ channel: UpdateChannel) {
        UpdateChannel.select(channel, in: defaults)
        if hasStarted {
            updater?.resetUpdateCycleAfterShortDelay()
        }
        refreshFromUpdater()
    }

    func resetUpdatePreferences() {
        SparkleUpdatePreferences.reset(in: controller == nil ? defaults : UserDefaults.standard)
        UpdateChannel.clearSelection(in: defaults)
        refreshFromUpdater()
        Self.logger.info("Update preferences reset to the values declared in Info.plist")
    }

    fileprivate var allowedChannels: Set<String> {
        UpdateChannel.selected(in: defaults).sparkleChannels
    }

    fileprivate func apply(_ event: AppUpdateEvent) {
        let next = phase.applying(event)
        guard next != phase else { return }
        phase = next
    }

    fileprivate func recordUpdatePrepared(_ item: SUAppcastItem) {
        guard let update = PreparedAppUpdate(sparkleVersion: item.versionString, displayVersion: item.displayVersionString) else {
            Self.logger.error("Update \(item.versionString, privacy: .public) has no numeric build")
            return
        }
        guard update != preparedUpdate else { return }
        preparedUpdate = update
    }

    fileprivate func recordReadyToInstallOnQuit(_ release: UpdateRelease, install: @escaping () -> Void) {
        installOnQuitNow = install
        apply(.readyToInstallOnQuit(release))
        Self.logger.info("Update \(release.version, privacy: .public) installs on quit")
    }

    fileprivate func recordUpdateCycleFinished(error: Error?) {
        refreshFromUpdater()
        guard let error else { return }
        let nsError = error as NSError
        guard nsError.code != Int(SUError.noUpdateError.rawValue) else { return }
        Self.logger.error("Update check failed: \(nsError.domain, privacy: .public) \(nsError.code, privacy: .public)")
    }

    // Sparkle holds the driver behind the install block weakly, so after an abort the block does nothing.
    fileprivate func recordUpdateAborted(error: Error) {
        let nsError = error as NSError
        guard nsError.code != Int(SUError.noUpdateError.rawValue) else { return }
        installOnQuitNow = nil
        preparedUpdate = nil
        // A relaunch handed to Sparkle never quit, so its approval must not cover a later Quit.
        AppRelauncher.shared.terminationWasCancelled()
        apply(.updateAborted)
        Self.logger.error("Update driver aborted: \(nsError.domain, privacy: .public) \(nsError.code, privacy: .public)")
    }

    // Skipping an update Sparkle already prepared cancels its install and reports no error, so no abort follows.
    fileprivate func recordPreparedUpdateSkipped() {
        installOnQuitNow = nil
        preparedUpdate = nil
        apply(.updateAborted)
        Self.logger.info("The prepared update was skipped")
    }

    private func observeUpdater() {
        guard let updater else { return }
        func mirror<Value>(_ keyPath: KeyPath<SPUUpdater, Value>) -> NSKeyValueObservation {
            updater.observe(keyPath, options: [.new]) { [weak self] _, _ in
                // A managed preference reaches `SUHost`'s defaults observer off the main thread.
                Task { @MainActor [weak self] in self?.refreshFromUpdater() }
            }
        }
        observations = [
            mirror(\.canCheckForUpdates),
            mirror(\.automaticallyChecksForUpdates),
            mirror(\.automaticallyDownloadsUpdates),
            mirror(\.allowsAutomaticUpdates),
            mirror(\.updateCheckInterval),
        ]
    }

    private func refreshFromUpdater() {
        channel = UpdateChannel.selected(in: defaults)
        guard let updater else {
            let stored = SparkleUpdatePreferences.Snapshot(defaults: defaults, infoDictionary: infoDictionary)
            canCheckForUpdates = false
            automaticallyChecksForUpdates = stored.automaticallyChecks
            automaticallyDownloadsUpdates = stored.automaticallyDownloads
            allowsAutomaticUpdates = stored.allowsAutomaticUpdates
            updateCheckInterval = stored.checkInterval
            lastUpdateCheckDate = stored.lastCheck
            return
        }
        canCheckForUpdates = updater.canCheckForUpdates
        automaticallyChecksForUpdates = updater.automaticallyChecksForUpdates
        automaticallyDownloadsUpdates = updater.automaticallyDownloadsUpdates
        allowsAutomaticUpdates = updater.allowsAutomaticUpdates
        updateCheckInterval = updater.updateCheckInterval
        // Not KVO-compliant, so it is read here and on the update-cycle callback.
        lastUpdateCheckDate = updater.lastUpdateCheckDate
    }
}

private extension UpdateRelease {
    init(_ item: SUAppcastItem) {
        self.init(version: item.displayVersionString, releaseNotesURL: item.fullReleaseNotesURL ?? item.releaseNotesURL)
    }
}

@MainActor
private final class SoftwareUpdaterDelegate: NSObject {
    weak var owner: SoftwareUpdater?
}

extension SoftwareUpdaterDelegate: SPUUpdaterDelegate {
    func allowedChannels(for updater: SPUUpdater) -> Set<String> {
        owner?.allowedChannels ?? []
    }

    func updater(_ updater: SPUUpdater, didFinishUpdateCycleFor updateCheck: SPUUpdateCheck, error: Error?) {
        owner?.recordUpdateCycleFinished(error: error)
    }

    func updater(_ updater: SPUUpdater, didAbortWithError error: Error) {
        owner?.recordUpdateAborted(error: error)
    }

    func updater(
        _ updater: SPUUpdater,
        userDidMake choice: SPUUserUpdateChoice,
        forUpdate updateItem: SUAppcastItem,
        state: SPUUserUpdateState
    ) {
        guard choice == .skip, state.stage == .installing else { return }
        owner?.recordPreparedUpdateSkipped()
    }

    // Before willInstallUpdateOnQuit for an update downloaded on its own, and the only call for one chosen in Sparkle's window.
    func updater(_ updater: SPUUpdater, didExtractUpdate item: SUAppcastItem) {
        owner?.recordUpdatePrepared(item)
    }

    // The update Sparkle downloaded on its own; returning true keeps the handler for Install Update.
    func updater(
        _ updater: SPUUpdater,
        willInstallUpdateOnQuit item: SUAppcastItem,
        immediateInstallationBlock immediateInstallHandler: @escaping () -> Void
    ) -> Bool {
        guard let owner else { return false }
        owner.recordReadyToInstallOnQuit(UpdateRelease(item), install: immediateInstallHandler)
        return true
    }
}

extension SoftwareUpdaterDelegate: @preconcurrency SPUStandardUserDriverDelegate {
    var supportsGentleScheduledUpdateReminders: Bool { true }

    // Sparkle asks for no side effects here; the reminder is recorded in the call that follows.
    func standardUserDriverShouldHandleShowingScheduledUpdate(
        _ update: SUAppcastItem,
        andInImmediateFocus immediateFocus: Bool
    ) -> Bool {
        immediateFocus
    }

    func standardUserDriverWillHandleShowingUpdate(
        _ handleShowingUpdate: Bool,
        forUpdate update: SUAppcastItem,
        state: SPUUserUpdateState
    ) {
        guard !handleShowingUpdate else { return }
        owner?.apply(.scheduledUpdateDeferred(UpdateRelease(update)))
    }

    func standardUserDriverDidReceiveUserAttention(forUpdate update: SUAppcastItem) {
        owner?.apply(.updateReceivedAttention)
    }

    func standardUserDriverWillFinishUpdateSession() {
        owner?.apply(.updateSessionFinished)
    }
}
