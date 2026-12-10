import Foundation
import TableProModels

nonisolated enum AppPreferences {
    static let cloudSyncEnabledKey = "com.TablePro.settings.cloudSyncEnabled"
    static let usageDataKey = "com.TablePro.settings.shareAnalytics"
    static let syncPasswordsKey = "com.TablePro.settings.syncPasswords"
    static let defaultPageSizeKey = "com.TablePro.settings.defaultPageSize"
    static let defaultSafeModeKey = "com.TablePro.settings.defaultSafeMode"
    // The previous stable reads only the key above and has three levels, so the level goes here too.
    static let exactDefaultSafeModeKey = "com.TablePro.settings.defaultSafeModeLevel"
    static let hideQueryPreviewInActivityKey = "com.TablePro.settings.hideQueryPreviewInActivity"
    static let rowLayoutKey = "com.TablePro.settings.rowLayout"

    static let pageSizeOptions: [Int] = [50, 100, 200, 500]

    static var isCloudSyncEnabled: Bool {
        ManagedAppConfiguration.current().settledICloudSync(UserDefaults.standard.bool(forKey: cloudSyncEnabledKey))
    }

    static var syncsPasswords: Bool {
        isCloudSyncEnabled && UserDefaults.standard.bool(forKey: syncPasswordsKey)
    }

    static var defaultPageSize: Int {
        guard let stored = UserDefaults.standard.object(forKey: defaultPageSizeKey) as? Int,
              pageSizeOptions.contains(stored) else { return 100 }
        return stored
    }

    static var defaultSafeMode: SafeModeLevel {
        defaultSafeMode(
            stored: UserDefaults.standard.string(forKey: defaultSafeModeKey),
            exact: UserDefaults.standard.string(forKey: exactDefaultSafeModeKey)
        )
    }

    // The exact level counts only while the first key still holds its spelling: the previous stable writes only that one.
    static func defaultSafeMode(stored: String?, exact: String?) -> SafeModeLevel {
        guard let stored else { return .off }
        let level = SafeModeLevel(wireValue: stored, isReadOnly: false)
        guard let exact else { return level }
        let exactLevel = SafeModeLevel(wireValue: exact, isReadOnly: false)
        return exactLevel.previousStableValue == stored ? exactLevel : level
    }

    static var hidesQueryPreviewInActivity: Bool {
        UserDefaults.standard.bool(forKey: hideQueryPreviewInActivityKey)
    }
}
