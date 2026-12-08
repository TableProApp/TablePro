import Foundation
@testable import TablePro
import Testing

@MainActor
@Suite(.serialized)
struct SoftwareUpdaterSandboxTests {
    private let suiteName = "SoftwareUpdaterSandboxTests-\(UUID().uuidString)"
    private let defaults: UserDefaults
    private static let plist: [String: Any] = [
        SparkleUpdatePreferences.automaticChecksKey: true,
        SparkleUpdatePreferences.automaticallyUpdateKey: true,
        SparkleUpdatePreferences.checkIntervalKey: 3_600,
    ]

    init() throws {
        defaults = try #require(UserDefaults(suiteName: suiteName))
    }

    private func makeUpdater(seededPhase: AppUpdatePhase? = nil) -> SoftwareUpdater {
        SoftwareUpdater(usesSparkle: false, defaults: defaults, infoDictionary: Self.plist, seededPhase: seededPhase)
    }

    private func cleanUp() {
        defaults.removePersistentDomain(forName: suiteName)
    }

    @Test("A sandboxed updater shows Info.plist's switches and a store that has never checked")
    func freshSandboxReadsInfoPlist() {
        defer { cleanUp() }
        let updater = makeUpdater()

        #expect(updater.automaticallyChecksForUpdates)
        #expect(updater.automaticallyDownloadsUpdates)
        #expect(updater.allowsAutomaticUpdates)
        #expect(updater.updateCheckInterval == 3_600)
        #expect(updater.lastUpdateCheckDate == nil)
        #expect(!updater.canCheckForUpdates)
    }

    @Test("Its switches write to its own suite, never to the standard domain")
    func switchesStayInTheSandbox() {
        defer { cleanUp() }
        let standardBefore = UserDefaults.standard.object(forKey: SparkleUpdatePreferences.automaticChecksKey) as? Bool
        let updater = makeUpdater()

        // Downloads first: with checks off, Sparkle ignores the downloads switch, and so does the sandbox.
        updater.setAutomaticallyDownloadsUpdates(false)
        updater.setAutomaticallyChecksForUpdates(false)

        #expect(!updater.automaticallyChecksForUpdates)
        #expect(!updater.automaticallyDownloadsUpdates)
        #expect(defaults.object(forKey: SparkleUpdatePreferences.automaticChecksKey) as? Bool == false)
        #expect(defaults.object(forKey: SparkleUpdatePreferences.automaticallyUpdateKey) as? Bool == false)
        #expect(UserDefaults.standard.object(forKey: SparkleUpdatePreferences.automaticChecksKey) as? Bool == standardBefore)
    }

    @Test("With checks off the downloads switch writes nothing, as Sparkle's does")
    func downloadsNeedChecks() {
        defer { cleanUp() }
        let updater = makeUpdater()
        updater.setAutomaticallyChecksForUpdates(false)

        updater.setAutomaticallyDownloadsUpdates(true)

        #expect(defaults.object(forKey: SparkleUpdatePreferences.automaticallyUpdateKey) == nil)
        #expect(!updater.automaticallyDownloadsUpdates)
    }

    @Test("Resetting clears the sandbox's own keys back to Info.plist's")
    func resetClearsTheSandbox() {
        defer { cleanUp() }
        let updater = makeUpdater()
        updater.setAutomaticallyChecksForUpdates(false)

        updater.resetUpdatePreferences()

        #expect(defaults.object(forKey: SparkleUpdatePreferences.automaticChecksKey) == nil)
        #expect(updater.automaticallyChecksForUpdates)
    }

    @Test("A UI test can seed a pending update, which only a sandbox honors")
    func seededPhase() {
        defer { cleanUp() }
        let release = UpdateRelease(version: "0.91.0", releaseNotesURL: nil)

        #expect(makeUpdater(seededPhase: .readyToInstall(release)).phase == .readyToInstall(release))
        #expect(makeUpdater().phase == .idle)
    }
}

struct SparkleUpdatePreferencesSnapshotTests {
    private static func snapshot(stored: [String: Any] = [:], plist: [String: Any]) throws -> SparkleUpdatePreferences.Snapshot {
        let suiteName = "SparkleUpdatePreferencesSnapshotTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }
        for (key, value) in stored {
            defaults.set(value, forKey: key)
        }
        return SparkleUpdatePreferences.Snapshot(defaults: defaults, infoDictionary: plist)
    }

    @Test("The user's choice wins over Info.plist's")
    func storedValueWins() throws {
        let snapshot = try Self.snapshot(
            stored: [SparkleUpdatePreferences.automaticChecksKey: false],
            plist: [SparkleUpdatePreferences.automaticChecksKey: true]
        )
        #expect(!snapshot.automaticallyChecks)
    }

    @Test("An interval of 0 turns checks off, as Sparkle reads it")
    func zeroIntervalTurnsChecksOff() throws {
        let snapshot = try Self.snapshot(
            stored: [SparkleUpdatePreferences.checkIntervalKey: 0],
            plist: [SparkleUpdatePreferences.automaticChecksKey: true]
        )
        #expect(!snapshot.automaticallyChecks)
    }

    @Test("Only Info.plist can forbid automatic installs, and then downloads read off")
    func plistForbidsAutomaticInstalls() throws {
        let snapshot = try Self.snapshot(
            stored: [SparkleUpdatePreferences.automaticallyUpdateKey: true, SparkleUpdatePreferences.allowsAutomaticUpdatesKey: true],
            plist: [SparkleUpdatePreferences.automaticChecksKey: true, SparkleUpdatePreferences.allowsAutomaticUpdatesKey: false]
        )
        #expect(!snapshot.allowsAutomaticUpdates)
        #expect(!snapshot.automaticallyDownloads)
    }

    @Test("With no interval anywhere, Sparkle's one day applies")
    func defaultInterval() throws {
        #expect(try Self.snapshot(plist: [:]).checkInterval == 86_400)
    }
}

struct UITestUpdatePhaseTests {
    @Test("The update hook reads available or ready with a version and an optional notes URL")
    func parsesPhases() {
        #expect(UITestLaunchEnvironment.parseUpdatePhase("available 0.91.0")
            == .available(UpdateRelease(version: "0.91.0", releaseNotesURL: nil)))
        #expect(UITestLaunchEnvironment.parseUpdatePhase("ready 0.91.0 https://example.com/notes")
            == .readyToInstall(UpdateRelease(version: "0.91.0", releaseNotesURL: URL(string: "https://example.com/notes"))))
        #expect(UITestLaunchEnvironment.parseUpdatePhase("ready") == nil)
        #expect(UITestLaunchEnvironment.parseUpdatePhase("installed 0.91.0") == nil)
    }
}
