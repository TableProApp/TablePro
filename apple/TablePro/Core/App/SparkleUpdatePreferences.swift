import Foundation

// Sparkle's own keys (SUConstants.m), read as `SUHost` reads them: the user's value first, then Info.plist's.
enum SparkleUpdatePreferences {
    static let automaticChecksKey = "SUEnableAutomaticChecks"
    static let checkIntervalKey = "SUScheduledCheckInterval"
    static let automaticallyUpdateKey = "SUAutomaticallyUpdate"
    static let allowsAutomaticUpdatesKey = "SUAllowsAutomaticUpdates"
    static let lastCheckTimeKey = "SULastCheckTime"

    static let userSettableKeys = [
        automaticChecksKey,
        checkIntervalKey,
        automaticallyUpdateKey,
    ]

    // Sparkle's own fallback when neither place names an interval (`SPUUpdaterSettings.defaultUpdateCheckInterval`).
    static let defaultCheckInterval: TimeInterval = 60 * 60 * 24

    static func reset(in defaults: UserDefaults) {
        for key in userSettableKeys {
            defaults.removeObject(forKey: key)
        }
    }

    // What an isolated store shows in place of Sparkle's settings, from its own suite, by `SPUUpdaterSettings`' rules.
    struct Snapshot: Equatable {
        let automaticallyChecks: Bool
        let automaticallyDownloads: Bool
        let allowsAutomaticUpdates: Bool
        let checkInterval: TimeInterval
        let lastCheck: Date?

        init(defaults: UserDefaults, infoDictionary: [String: Any]) {
            func number(_ key: String) -> NSNumber? {
                defaults.object(forKey: key) as? NSNumber ?? infoDictionary[key] as? NSNumber
            }
            checkInterval = number(checkIntervalKey)?.doubleValue ?? defaultCheckInterval
            // An interval of 0 turns checks off, as Sparkle 1.1 stored it.
            automaticallyChecks = Int(checkInterval) != 0 && (number(automaticChecksKey)?.boolValue ?? false)
            // Only the developer's Info.plist can allow or forbid automatic installs.
            allowsAutomaticUpdates = (infoDictionary[allowsAutomaticUpdatesKey] as? NSNumber)?.boolValue ?? automaticallyChecks
            automaticallyDownloads = allowsAutomaticUpdates && (number(automaticallyUpdateKey)?.boolValue ?? false)
            lastCheck = defaults.object(forKey: lastCheckTimeKey) as? Date
        }
    }
}
