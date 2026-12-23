import Foundation
import os

final class AppSettingsStorage: Sendable {
    static let shared = AppSettingsStorage()
    private static let logger = Logger(subsystem: "com.TablePro", category: "AppSettingsStorage")

    private let defaults: UserDefaults
    private let decoder = JSONDecoder()
    private let encoder = JSONEncoder()

    private enum Keys {
        static let general = "com.TablePro.settings.general"
        static let appearance = "com.TablePro.settings.appearance"
        static let appearanceMode = "com.TablePro.settings.appearanceMode"
        static let editor = "com.TablePro.settings.editor"
        static let formatter = "com.TablePro.settings.formatter"
        static let dataGrid = "com.TablePro.settings.dataGrid"
        static let valueColors = "com.TablePro.settings.valueColors"
        static let history = "com.TablePro.settings.history"
        static let tabs = "com.TablePro.settings.tabs"
        static let keyboard = "com.TablePro.settings.keyboard"
        static let ai = "com.TablePro.settings.ai"
        static let sync = "com.TablePro.settings.sync"
        static let mcp = "com.TablePro.settings.mcp"
        static let notifications = "com.TablePro.settings.notifications"
        static let typography = "com.TablePro.settings.typography"
        // Builds before the setup guide wrote it when their welcome sheet closed; read only as proof of an earlier launch.
        static let hasSeenWelcomeSheet = "com.TablePro.settings.hasCompletedOnboarding"
        static let setupGuideSeen = "com.TablePro.settings.setupGuideSeen"
        static let startupReopenMigration = "com.TablePro.settings.didMigrateStartupToReopenLast"
        // One height per editor kind, before a height belonged to its column.
        static let retiredFieldHeights = [
            "rightSidebar.jsonFieldHeight",
            "com.TablePro.rightSidebar.jsonFieldHeight",
            "com.TablePro.rightSidebar.textFieldHeight",
            "com.TablePro.rightSidebar.geometryFieldHeight",
            "com.TablePro.settings.didMigrateJsonFieldHeightKey",
        ]
    }

    // Not `.standard`: a UI test runs against a per-sandbox suite, and the standard domain leaked the onboarding flag between runs.
    init(userDefaults: UserDefaults = AppStorageEnvironment.shared.defaults) {
        self.defaults = userDefaults
    }

    func loadGeneral() -> GeneralSettings {
        load(key: Keys.general, default: .default)
    }

    func saveGeneral(_ settings: GeneralSettings) {
        save(settings, key: Keys.general)
    }

    // Every launch since 0.51.0 sets the startup migration flag, with no user action; read it before this launch does.
    func hasLaunchedBefore() -> Bool {
        defaults.object(forKey: Keys.startupReopenMigration) != nil || defaults.bool(forKey: Keys.hasSeenWelcomeSheet)
    }

    func migrateStartupBehaviorToReopenLastIfNeeded() {
        guard !defaults.bool(forKey: Keys.startupReopenMigration) else { return }
        defaults.set(true, forKey: Keys.startupReopenMigration)

        guard defaults.data(forKey: Keys.general) != nil else { return }
        var general = loadGeneral()
        guard general.startupBehavior == .showWelcome else { return }
        general.startupBehavior = .reopenLast
        saveGeneral(general)
    }

    func removeRetiredFieldHeightKeys() {
        for key in Keys.retiredFieldHeights where defaults.object(forKey: key) != nil {
            defaults.removeObject(forKey: key)
        }
    }

    func loadAppearance() -> AppearanceSettings {
        load(key: Keys.appearance, default: .default)
    }

    func saveAppearance(_ settings: AppearanceSettings) {
        save(settings, key: Keys.appearance)
    }

    // Older builds kept the mode in the synced appearance blob; the first load moves it, since the blob's next save drops it.
    func loadAppearanceMode() -> AppAppearanceMode {
        if let stored = defaults.string(forKey: Keys.appearanceMode) {
            guard let mode = AppAppearanceMode(rawValue: stored) else {
                Self.logger.error("Unknown appearance mode \(stored, privacy: .public)")
                return .auto
            }
            return mode
        }

        let carried = legacyAppearanceMode() ?? .auto
        saveAppearanceMode(carried)
        return carried
    }

    func saveAppearanceMode(_ mode: AppAppearanceMode) {
        defaults.set(mode.rawValue, forKey: Keys.appearanceMode)
    }

    func loadDockIcon() -> DockIcon {
        defaults.string(forKey: DockIcon.preferenceKey).flatMap(DockIcon.init(rawValue:)) ?? .system
    }

    func saveDockIcon(_ icon: DockIcon) {
        defaults.set(icon.rawValue, forKey: DockIcon.preferenceKey)
    }

    private struct LegacyAppearanceModeField: Decodable {
        var appearanceMode: AppAppearanceMode?
    }

    private func legacyAppearanceMode() -> AppAppearanceMode? {
        guard let data = defaults.data(forKey: Keys.appearance) else { return nil }
        do {
            return try decoder.decode(LegacyAppearanceModeField.self, from: data).appearanceMode
        } catch {
            Self.logger.error("Failed to read the appearance mode from the appearance settings: \(error)")
            return nil
        }
    }

    // The first launch with no typography setting lifts the fonts out of the old theme files, so an upgrade keeps them.
    func loadTypography(
        systemIsDark: Bool,
        legacyThemesDirectory: URL = ThemeCatalog.defaultUserDirectory
    ) -> TypographySettings {
        if let stored = defaults.data(forKey: Keys.typography) {
            do {
                return try decoder.decode(TypographySettings.self, from: stored)
            } catch {
                Self.logger.error("Failed to decode typography settings: \(error)")
                return .default
            }
        }

        let carried = LegacyThemeFonts.read(
            appearance: loadAppearance(),
            mode: loadAppearanceMode(),
            systemIsDark: systemIsDark,
            themesDirectory: legacyThemesDirectory
        )
        saveTypography(carried)
        return carried
    }

    func saveTypography(_ settings: TypographySettings) {
        save(settings, key: Keys.typography)
    }

    func loadEditor() -> EditorSettings {
        load(key: Keys.editor, default: .default)
    }

    func saveEditor(_ settings: EditorSettings) {
        save(settings, key: Keys.editor)
    }

    func loadFormatter() -> SQLFormatterSettings {
        load(key: Keys.formatter, default: .default)
    }

    func saveFormatter(_ settings: SQLFormatterSettings) {
        save(settings, key: Keys.formatter)
    }

    func loadDataGrid() -> DataGridSettings {
        load(key: Keys.dataGrid, default: .default)
    }

    func saveDataGrid(_ settings: DataGridSettings) {
        save(settings, key: Keys.dataGrid)
    }

    func loadValueColors() -> ValueColorSettings {
        load(key: Keys.valueColors, default: .default)
    }

    func saveValueColors(_ settings: ValueColorSettings) {
        save(settings, key: Keys.valueColors)
    }

    func loadHistory() -> HistorySettings {
        load(key: Keys.history, default: .default)
    }

    func saveHistory(_ settings: HistorySettings) {
        save(settings, key: Keys.history)
    }

    func loadTabs() -> TabSettings {
        load(key: Keys.tabs, default: .default)
    }

    func saveTabs(_ settings: TabSettings) {
        save(settings, key: Keys.tabs)
    }

    func loadKeyboard() -> KeyboardSettings {
        load(key: Keys.keyboard, default: KeyboardSettings.default).sanitized()
    }

    func saveKeyboard(_ settings: KeyboardSettings) {
        save(settings, key: Keys.keyboard)
    }

    func loadAI() -> AISettings {
        load(key: Keys.ai, default: .default)
    }

    func saveAI(_ settings: AISettings) {
        save(settings, key: Keys.ai)
    }

    func loadSync() -> SyncSettings {
        load(key: Keys.sync, default: .default)
    }

    func saveSync(_ settings: SyncSettings) {
        save(settings, key: Keys.sync)
    }

    func loadNotifications() -> NotificationSettings {
        load(key: Keys.notifications, default: .default)
    }

    func saveNotifications(_ settings: NotificationSettings) {
        save(settings, key: Keys.notifications)
    }

    func loadMCP() -> MCPSettings {
        load(key: Keys.mcp, default: .default)
    }

    func saveMCP(_ settings: MCPSettings) {
        save(settings, key: Keys.mcp)
    }

    func saveLastDatabase(_ database: String?, for connectionId: UUID) {
        if let database {
            defaults.set(database, forKey: "com.TablePro.lastSelectedDatabase.\(connectionId)")
        } else {
            defaults.removeObject(forKey: "com.TablePro.lastSelectedDatabase.\(connectionId)")
        }
    }

    func loadLastDatabase(for connectionId: UUID) -> String? {
        defaults.string(forKey: "com.TablePro.lastSelectedDatabase.\(connectionId)")
    }

    func saveLastSchema(_ schema: String?, for connectionId: UUID) {
        if let schema {
            defaults.set(schema, forKey: "com.TablePro.lastSelectedSchema.\(connectionId)")
        } else {
            defaults.removeObject(forKey: "com.TablePro.lastSelectedSchema.\(connectionId)")
        }
    }

    func loadLastSchema(for connectionId: UUID) -> String? {
        defaults.string(forKey: "com.TablePro.lastSelectedSchema.\(connectionId)")
    }

    private static let syncedCategoryKeys: [String: String] = [
        AppSettingsCategory.general: Keys.general,
        AppSettingsCategory.appearance: Keys.appearance,
        AppSettingsCategory.editor: Keys.editor,
        AppSettingsCategory.dataGrid: Keys.dataGrid,
        AppSettingsCategory.history: Keys.history,
        AppSettingsCategory.tabs: Keys.tabs,
        AppSettingsCategory.keyboard: Keys.keyboard,
        AppSettingsCategory.ai: Keys.ai,
        AppSettingsCategory.notifications: Keys.notifications,
        AppSettingsCategory.formatter: Keys.formatter,
        AppSettingsCategory.valueColors: Keys.valueColors,
    ]

    // What sync reads of a category, as saved: nil for one never saved here, which reads as defaults this Mac never
    // chose. The caller decodes it, so a saved value that no longer decodes fails instead of reading as the defaults.
    func storedData(forCategory category: String) -> Data? {
        Self.syncedCategoryKeys[category].flatMap { defaults.data(forKey: $0) }
    }

    // A pulled category saved as sent, even when it equals the defaults the manager already holds.
    func store<Value: Encodable>(_ value: Value, forCategory category: String) {
        guard let key = Self.syncedCategoryKeys[category] else { return }
        save(value, key: key)
    }

    func hasSeenSetupGuide() -> Bool {
        defaults.bool(forKey: Keys.setupGuideSeen)
    }

    func markSetupGuideSeen() {
        defaults.set(true, forKey: Keys.setupGuideSeen)
    }

    func resetToDefaults() {
        var general = GeneralSettings.default
        // Share usage data is a consent choice, so a reset keeps it.
        general.shareAnalytics = loadGeneral().shareAnalytics
        saveGeneral(general)
        saveAppearance(.default)
        saveAppearanceMode(.auto)
        saveDockIcon(.system)
        saveEditor(.default)
        saveFormatter(.default)
        saveDataGrid(.default)
        saveValueColors(.default)
        saveHistory(.default)
        saveTabs(.default)
        saveKeyboard(.default)
        saveAI(loadAI().resetKeepingProviders)
        saveSync(.default)
        saveMCP(.default)
        saveNotifications(.default)
        saveTypography(.default)
        defaults.removeObject(forKey: PreferenceKeys.selectedSettingsPane.name)
        defaults.removeObject(forKey: PreferenceKeys.rowInspectorFieldHeights.name)
        defaults.removeObject(forKey: PreferenceKeys.rowInspectorGeometryFieldMode.name)
        defaults.removeObject(forKey: SidebarPersistenceKey.defaultLayout)
        RoutineDebugOptionStore(defaults: { [defaults] in defaults }).removeAll()
    }

    private func load<T: Codable>(key: String, default defaultValue: T) -> T {
        guard let data = defaults.data(forKey: key) else {
            return defaultValue
        }

        do {
            return try decoder.decode(T.self, from: data)
        } catch {
            Self.logger.error("Failed to decode settings for \(key): \(error)")
            return defaultValue
        }
    }

    private func save<T: Encodable>(_ value: T, key: String) {
        do {
            let data = try encoder.encode(value)
            defaults.set(data, forKey: key)
        } catch {
            Self.logger.error("Failed to encode settings for \(key): \(error)")
        }
    }
}
