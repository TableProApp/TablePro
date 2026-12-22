//
//  FilterSettingsStorage.swift
//  TablePro
//

import Combine
import Foundation
import os

enum FilterDefaultColumn: String, CaseIterable, Identifiable, Codable {
    case rawSQL = "rawSQL"
    case primaryKey = "primaryKey"
    case anyColumn = "anyColumn"

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .rawSQL: return String(localized: "Raw SQL")
        case .primaryKey: return String(localized: "Primary Key")
        case .anyColumn: return String(localized: "First Column")
        }
    }

    // The clause opens a mode of its own, so a new condition row under it takes the primary key.
    func columnName(columns: [String], primaryKeyColumn: String?) -> String {
        switch self {
        case .rawSQL, .primaryKey:
            return primaryKeyColumn ?? columns.first ?? ""
        case .anyColumn:
            return columns.first ?? ""
        }
    }
}

enum FilterDefaultOperator: String, CaseIterable, Identifiable, Codable {
    case equal = "equal"
    case contains = "contains"

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .equal: return FilterOperator.equal.displayName
        case .contains: return FilterOperator.contains.displayName
        }
    }

    var settingsFooter: String {
        switch self {
        case .equal:
            return String(localized: "New conditions match a value exactly.")
        case .contains:
            return String(localized: "Text columns start with contains, which ignores case. Other columns start with equals.")
        }
    }

    // Contains on a number or a date is a text match the engine may refuse, so only text columns take it.
    func filterOperator(isTextColumn: Bool) -> FilterOperator {
        switch self {
        case .equal: return .equal
        case .contains: return isTextColumn ? .contains : .equal
        }
    }
}

// Only the column picker follows it: a new row's default column and the value completions keep table order.
enum FilterColumnOrder: String, CaseIterable, Identifiable, Codable {
    case table = "table"
    case alphabetical = "alphabetical"

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .table: return String(localized: "Table Order")
        case .alphabetical: return String(localized: "Alphabetical")
        }
    }

    func ordered(_ names: [String]) -> [String] {
        switch self {
        case .table: return names
        case .alphabetical: return names.sorted(by: Self.precedesAlphabetically)
        }
    }

    // Finder order, so col2 lands before col10; the ordinal compare keeps names the locale ties in a fixed order.
    static func precedesAlphabetically(_ lhs: String, _ rhs: String) -> Bool {
        switch lhs.localizedStandardCompare(rhs) {
        case .orderedAscending: return true
        case .orderedDescending: return false
        case .orderedSame: return lhs < rhs
        }
    }
}

/// What reopening a table does with the filter rows saved for it.
enum FilterRestoreBehavior: String, CaseIterable, Identifiable, Codable {
    case restoreAndApply = "restoreAndApply"
    case restoreWithoutApplying = "restoreWithoutApplying"
    case dontSave = "dontSave"

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .restoreAndApply: return String(localized: "Restore and apply")
        case .restoreWithoutApplying: return String(localized: "Restore without applying")
        case .dontSave: return String(localized: "Don't save")
        }
    }

    var savesToDisk: Bool {
        self != .dontSave
    }

    var settingsFooter: String {
        switch self {
        case .restoreAndApply:
            return String(localized: "Reopening a table runs the filter it was last showing.")
        case .restoreWithoutApplying:
            return String(localized: "Reopening a table brings its filter rows back unapplied. Press Apply to run them.")
        case .dontSave:
            return String(localized: "Filters last as long as the tab. Filters already saved are kept, not deleted.")
        }
    }
}

/// The single enum that used to answer both "is the bar open when a table opens" and "what happens
/// to the rows saved for it". Kept only to read a settings file written before the two were split.
private enum LegacyFilterPanelDefaultState: String, Codable {
    case restoreLast
    case alwaysShow
    case alwaysHide

    var restoreBehavior: FilterRestoreBehavior {
        self == .alwaysHide ? .dontSave : .restoreAndApply
    }

    var alwaysShowPanel: Bool {
        self == .alwaysShow
    }
}

struct FilterSettings: Codable, Equatable {
    var defaultColumn: FilterDefaultColumn
    var defaultOperator: FilterDefaultOperator
    var restoreBehavior: FilterRestoreBehavior
    var alwaysShowPanel: Bool
    var columnOrder: FilterColumnOrder

    init(
        defaultColumn: FilterDefaultColumn = .primaryKey,
        defaultOperator: FilterDefaultOperator = .contains,
        restoreBehavior: FilterRestoreBehavior = .restoreAndApply,
        alwaysShowPanel: Bool = false,
        columnOrder: FilterColumnOrder = .table
    ) {
        self.defaultColumn = defaultColumn
        self.defaultOperator = defaultOperator
        self.restoreBehavior = restoreBehavior
        self.alwaysShowPanel = alwaysShowPanel
        self.columnOrder = columnOrder
    }

    private enum CodingKeys: String, CodingKey {
        case defaultColumn, defaultOperator, restoreBehavior, alwaysShowPanel, columnOrder, panelState
    }

    /// Reads the split fields, and falls back to the single `panelState` a file written before the
    /// split carries. Doing it in the decoder rather than behind a one-shot UserDefaults flag keeps
    /// it idempotent: the flag version rewrote a stored `alwaysHide` to `restoreLast` once and left
    /// anyone who set it afterwards stranded.
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let legacy = try container.decodeIfPresent(LegacyFilterPanelDefaultState.self, forKey: .panelState)
        self.defaultColumn = try container.decodeIfPresent(FilterDefaultColumn.self, forKey: .defaultColumn) ?? .primaryKey
        self.defaultOperator = try container.decodeIfPresent(
            FilterDefaultOperator.self, forKey: .defaultOperator
        ) ?? .contains
        self.restoreBehavior = try container.decodeIfPresent(
            FilterRestoreBehavior.self, forKey: .restoreBehavior
        ) ?? legacy?.restoreBehavior ?? .restoreAndApply
        self.alwaysShowPanel = try container.decodeIfPresent(
            Bool.self, forKey: .alwaysShowPanel
        ) ?? legacy?.alwaysShowPanel ?? false
        // An order a later build added must not throw here, or every filter setting falls back to its default.
        self.columnOrder = (try? container.decodeIfPresent(FilterColumnOrder.self, forKey: .columnOrder)) ?? .table
    }

    /// `panelState` goes back in as the nearest of the three old cases. A build from before the
    /// split decodes this type with a synthesized initializer that requires the key, so leaving it
    /// out makes a rollback throw and fall back to defaults, taking Default Column and Default
    /// Operator with it.
    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(defaultColumn, forKey: .defaultColumn)
        try container.encode(defaultOperator, forKey: .defaultOperator)
        try container.encode(restoreBehavior, forKey: .restoreBehavior)
        try container.encode(alwaysShowPanel, forKey: .alwaysShowPanel)
        try container.encode(columnOrder, forKey: .columnOrder)
        try container.encode(legacyPanelState, forKey: .panelState)
    }

    private var legacyPanelState: LegacyFilterPanelDefaultState {
        if alwaysShowPanel { return .alwaysShow }
        return restoreBehavior.savesToDisk ? .restoreLast : .alwaysHide
    }
}

@MainActor
final class FilterSettingsStorage: ObservableObject, TableScopedSettingsStore {
    static let shared = FilterSettingsStorage()
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "FilterSettingsStorage")

    private static let legacyLastFiltersKeyPrefix = "com.TablePro.filter.lastFilters."
    private static let legacyKnownFilterKeysKey = "com.TablePro.filter.knownFilterKeys"
    private static let migrationCompleteKey = "com.TablePro.filterStateMigrationComplete"
    private static let compositeKeyMigrationKey = "com.TablePro.filterStateCompositeKeyMigrationComplete"
    private static let settingsKey = "com.TablePro.filter.settings"
    private static let browseKeySuffix = ".browse"

    private let defaults: UserDefaults

    private let filterStateDirectory: URL
    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()
    private let ioQueue = DispatchQueue(label: "com.TablePro.FilterSettingsStorage.io", qos: .utility)

    // Published so an open filter bar and the Settings page follow a change made in the other.
    @Published private(set) var settings: FilterSettings
    private var lastFiltersCache: [String: PersistedFilterState] = [:]
    private var browseSearchCache: [String: BrowseSearchState] = [:]

    private convenience init() {
        self.init(filterStateDirectory: Self.resolvedFilterStateDirectory(), defaults: AppStorageEnvironment.shared.defaults)
    }

    init(filterStateDirectory: URL, defaults: UserDefaults) {
        self.filterStateDirectory = filterStateDirectory
        self.defaults = defaults
        self.settings = Self.decodedSettings(from: defaults)

        do {
            try FileManager.default.createDirectory(
                at: filterStateDirectory,
                withIntermediateDirectories: true
            )
        } catch {
            Self.logger.error("Failed to create filter state directory: \(error.localizedDescription)")
        }

        Self.performMigrationIfNeeded(filterStateDirectory: filterStateDirectory, defaults: defaults)
        Self.performCompositeKeyMigrationIfNeeded(filterStateDirectory: filterStateDirectory, defaults: defaults)
    }

    private static func decodedSettings(from defaults: UserDefaults) -> FilterSettings {
        guard let data = defaults.data(forKey: settingsKey) else { return FilterSettings() }
        do {
            return try JSONDecoder().decode(FilterSettings.self, from: data)
        } catch {
            logger.error("Failed to decode filter settings: \(error)")
            return FilterSettings()
        }
    }

    func saveSettings(_ newSettings: FilterSettings) {
        guard newSettings != settings else { return }
        settings = newSettings
        do {
            let data = try encoder.encode(newSettings)
            defaults.set(data, forKey: Self.settingsKey)
        } catch {
            Self.logger.error("Failed to encode filter settings: \(error)")
        }
    }

    func resetSettings() {
        defaults.removeObject(forKey: Self.settingsKey)
        settings = FilterSettings()
    }

    func loadLastFilters(
        for tableName: String,
        connectionId: UUID,
        databaseName: String,
        schemaName: String?
    ) -> [TableFilter] {
        loadLastFilterState(
            for: tableName,
            connectionId: connectionId,
            databaseName: databaseName,
            schemaName: schemaName
        ).filters
    }

    func loadLastFilterState(
        for tableName: String,
        connectionId: UUID,
        databaseName: String,
        schemaName: String?
    ) -> PersistedFilterState {
        let key = compositeKey(
            tableName: tableName,
            connectionId: connectionId,
            databaseName: databaseName,
            schemaName: schemaName
        )
        if let cached = lastFiltersCache[key] { return cached }

        let fileURL = fileURL(forKey: key)
        guard FileManager.default.fileExists(atPath: fileURL.path) else {
            let empty = PersistedFilterState(filters: [])
            lastFiltersCache[key] = empty
            return empty
        }

        do {
            let data = try Data(contentsOf: fileURL)
            let state = try decoder.decode(PersistedFilterState.self, from: data)
            lastFiltersCache[key] = state
            return state
        } catch {
            Self.logger.error("Failed to load last filters for \(tableName): \(error)")
            let empty = PersistedFilterState(filters: [])
            lastFiltersCache[key] = empty
            return empty
        }
    }

    func saveLastFilters(
        _ state: PersistedFilterState,
        for tableName: String,
        connectionId: UUID,
        databaseName: String,
        schemaName: String?
    ) {
        let key = compositeKey(
            tableName: tableName,
            connectionId: connectionId,
            databaseName: databaseName,
            schemaName: schemaName
        )
        let fileURL = fileURL(forKey: key)

        guard !state.filters.isEmpty else {
            lastFiltersCache[key] = PersistedFilterState(filters: [], isApplied: false)
            ioQueue.async {
                try? FileManager.default.removeItem(at: fileURL)
            }
            return
        }

        lastFiltersCache[key] = state
        do {
            let data = try encoder.encode(state)
            ioQueue.async {
                do {
                    try data.write(to: fileURL, options: .atomic)
                } catch {
                    Self.logger.error("Failed to persist last filters for \(tableName): \(error.localizedDescription)")
                }
            }
        } catch {
            Self.logger.error("Failed to encode last filters for \(tableName): \(error)")
        }
    }

    func clearLastFilters(
        for tableName: String,
        connectionId: UUID,
        databaseName: String,
        schemaName: String?
    ) {
        let key = compositeKey(
            tableName: tableName,
            connectionId: connectionId,
            databaseName: databaseName,
            schemaName: schemaName
        )
        let fileURL = fileURL(forKey: key)
        /// Cached as empty rather than removed. The delete runs on `ioQueue`, so a load between this
        /// call and that work finds no cache entry, reads the file that is still there, and hands
        /// back the filters the user just cleared.
        lastFiltersCache[key] = PersistedFilterState(filters: [])
        ioQueue.async {
            try? FileManager.default.removeItem(at: fileURL)
        }
    }

    /// Forgets a dropped table's filters and its browse search.
    ///
    /// Both caches are written as absent rather than removed, for the reason `clearLastFilters`
    /// gives: the file delete runs on `ioQueue`, so a load arriving first would find no cache
    /// entry, read the file that is still there, and hand back the settings of a table that no
    /// longer exists.
    func dropTable(_ scope: TableScope) {
        guard let database = scope.database else { return }
        clearLastFilters(
            for: scope.table,
            connectionId: scope.connectionId,
            databaseName: database,
            schemaName: scope.schema
        )
        let browse = browseKey(
            tableName: scope.table,
            connectionId: scope.connectionId,
            databaseName: database,
            schemaName: scope.schema
        )
        browseSearchCache[browse] = BrowseSearchState()
        let browseURL = fileURL(forKey: browse)
        ioQueue.async {
            try? FileManager.default.removeItem(at: browseURL)
        }
    }

    /// Every key under the container is cached as absent rather than dropped from the cache, for the
    /// reason `dropTable` gives: a missing entry sends the next read to a file the queued sweep has
    /// not reached yet, and the settings of a table that no longer exists come back as authoritative.
    /// The keys come from the cache and from the directory together, because one holds what was
    /// written this session and the other what was written before it.
    func dropContainer(connectionId: UUID, database: String, schema: String?) {
        let prefix = TableScope.storagePrefix(connectionId: connectionId, database: database, schema: schema)
        var keys = Set(lastFiltersCache.keys.filter { $0.hasPrefix(prefix) })
        keys.formUnion(browseSearchCache.keys.filter { $0.hasPrefix(prefix) })
        if let files = try? FileManager.default.contentsOfDirectory(
            at: filterStateDirectory, includingPropertiesForKeys: nil
        ) {
            for file in files where file.pathExtension == "json" {
                let key = file.deletingPathExtension().lastPathComponent
                if key.hasPrefix(prefix) { keys.insert(key) }
            }
        }
        for key in keys {
            if key.hasSuffix(Self.browseKeySuffix) {
                browseSearchCache[key] = BrowseSearchState()
            } else {
                lastFiltersCache[key] = PersistedFilterState(filters: [], isApplied: false)
            }
        }

        /// Swept by prefix on the queue rather than by the keys above, so a write still queued when
        /// this ran is deleted too: the queue is serial, so that write lands first.
        let directory = filterStateDirectory
        ioQueue.async {
            let fm = FileManager.default
            guard let files = try? fm.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            else { return }
            for file in files where file.lastPathComponent.hasPrefix(prefix) {
                try? fm.removeItem(at: file)
            }
        }
    }

    /// Moves a table's saved filters onto its new name. A rename keeps the columns the filters
    /// name, so the working set is still valid; leaving it behind would silently drop it.
    func renameTable(from oldScope: TableScope, to newScope: TableScope) {
        let oldKey = oldScope.storageComponent
        let newKey = newScope.storageComponent
        guard oldKey != newKey else { return }
        let oldBrowseKey = oldKey + Self.browseKeySuffix
        let newBrowseKey = newKey + Self.browseKeySuffix
        lastFiltersCache[newKey] = lastFiltersCache.removeValue(forKey: oldKey)
        browseSearchCache[newBrowseKey] = browseSearchCache.removeValue(forKey: oldBrowseKey)

        let moves = [(oldKey, newKey), (oldBrowseKey, newBrowseKey)].map { source, destination in
            (fileURL(forKey: source), fileURL(forKey: destination))
        }
        ioQueue.async {
            let fm = FileManager.default
            for (source, destination) in moves where fm.fileExists(atPath: source.path) {
                try? fm.removeItem(at: destination)
                try? fm.moveItem(at: source, to: destination)
            }
        }
    }

    /// Moves every table's saved filters from one container to another, by rewriting the part of
    /// each key that names the container. Keyed by prefix rather than by walking the table list,
    /// because that list is loaded lazily and a table nobody opened this session still has a file.
    func renameContainer(
        connectionId: UUID,
        fromDatabase: String,
        fromSchema: String?,
        toDatabase: String,
        toSchema: String?
    ) {
        let oldPrefix = TableScope.storagePrefix(
            connectionId: connectionId, database: fromDatabase, schema: fromSchema
        )
        let newPrefix = TableScope.storagePrefix(
            connectionId: connectionId, database: toDatabase, schema: toSchema
        )
        guard oldPrefix != newPrefix else { return }

        lastFiltersCache = Self.rekeyed(lastFiltersCache, fromPrefix: oldPrefix, toPrefix: newPrefix)
        browseSearchCache = Self.rekeyed(browseSearchCache, fromPrefix: oldPrefix, toPrefix: newPrefix)

        let directory = filterStateDirectory
        ioQueue.async {
            let fm = FileManager.default
            guard let files = try? fm.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            else { return }
            for file in files where file.pathExtension == "json" {
                let key = file.deletingPathExtension().lastPathComponent
                guard key.hasPrefix(oldPrefix) else { continue }
                let moved = directory.appendingPathComponent("\(newPrefix + key.dropFirst(oldPrefix.count)).json")
                try? fm.removeItem(at: moved)
                try? fm.moveItem(at: file, to: moved)
            }
        }
    }

    func waitForPendingDiskWrites() {
        ioQueue.sync {}
    }

    func loadBrowseSearch(
        for tableName: String,
        connectionId: UUID,
        databaseName: String,
        schemaName: String?
    ) -> BrowseSearchState {
        let key = browseKey(
            tableName: tableName,
            connectionId: connectionId,
            databaseName: databaseName,
            schemaName: schemaName
        )
        if let cached = browseSearchCache[key] { return cached }

        let fileURL = fileURL(forKey: key)
        guard FileManager.default.fileExists(atPath: fileURL.path) else {
            let empty = BrowseSearchState()
            browseSearchCache[key] = empty
            return empty
        }

        do {
            let data = try Data(contentsOf: fileURL)
            let state = try decoder.decode(BrowseSearchState.self, from: data)
            browseSearchCache[key] = state
            return state
        } catch {
            Self.logger.error("Failed to load browse search for \(tableName): \(error)")
            let empty = BrowseSearchState()
            browseSearchCache[key] = empty
            return empty
        }
    }

    func saveBrowseSearch(
        _ state: BrowseSearchState,
        for tableName: String,
        connectionId: UUID,
        databaseName: String,
        schemaName: String?
    ) {
        let key = browseKey(
            tableName: tableName,
            connectionId: connectionId,
            databaseName: databaseName,
            schemaName: schemaName
        )
        let fileURL = fileURL(forKey: key)

        guard state.isActive else {
            browseSearchCache.removeValue(forKey: key)
            ioQueue.async {
                try? FileManager.default.removeItem(at: fileURL)
            }
            return
        }

        do {
            let data = try encoder.encode(state)
            browseSearchCache[key] = state
            ioQueue.async {
                do {
                    try data.write(to: fileURL, options: .atomic)
                } catch {
                    Self.logger.error("Failed to persist browse search for \(tableName): \(error.localizedDescription)")
                }
            }
        } catch {
            Self.logger.error("Failed to encode browse search for \(tableName): \(error)")
        }
    }

    private func browseKey(
        tableName: String,
        connectionId: UUID,
        databaseName: String,
        schemaName: String?
    ) -> String {
        compositeKey(
            tableName: tableName,
            connectionId: connectionId,
            databaseName: databaseName,
            schemaName: schemaName
        ) + Self.browseKeySuffix
    }

    func purgeConnections(_ connectionIds: Set<UUID>) {
        guard !connectionIds.isEmpty else { return }

        let encodedPrefixes = connectionIds.map { TableScope.storagePrefix(connectionId: $0) }
        let matchesConnection: (String) -> Bool = { name in
            encodedPrefixes.contains { name.hasPrefix($0) }
        }

        lastFiltersCache = lastFiltersCache.filter { !matchesConnection($0.key) }
        browseSearchCache = browseSearchCache.filter { !matchesConnection($0.key) }

        let directory = filterStateDirectory
        ioQueue.async {
            let fm = FileManager.default
            do {
                let files = try fm.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
                for file in files where encodedPrefixes.contains(where: { file.lastPathComponent.hasPrefix($0) }) {
                    try? fm.removeItem(at: file)
                }
            } catch {
                Self.logger.error("Failed to enumerate filter state directory: \(error.localizedDescription)")
            }
        }
    }

    private static func rekeyed<Value>(
        _ cache: [String: Value],
        fromPrefix oldPrefix: String,
        toPrefix newPrefix: String
    ) -> [String: Value] {
        var rekeyed = cache
        for key in cache.keys where key.hasPrefix(oldPrefix) {
            rekeyed[newPrefix + key.dropFirst(oldPrefix.count)] = rekeyed.removeValue(forKey: key)
        }
        return rekeyed
    }

    private func fileURL(forKey key: String) -> URL {
        filterStateDirectory.appendingPathComponent("\(key).json")
    }

    private func compositeKey(
        tableName: String,
        connectionId: UUID,
        databaseName: String,
        schemaName: String?
    ) -> String {
        CompositeStorageKey.make(
            connectionId: connectionId,
            databaseName: databaseName,
            schemaName: schemaName,
            tableName: tableName
        )
    }

    private static func resolvedFilterStateDirectory() -> URL {
        let appSupport = AppStorageEnvironment.shared.applicationSupportRoot
        return appSupport
            .appendingPathComponent("TablePro", isDirectory: true)
            .appendingPathComponent("FilterState", isDirectory: true)
    }

    private static func performMigrationIfNeeded(filterStateDirectory: URL, defaults: UserDefaults) {
        guard !defaults.bool(forKey: migrationCompleteKey) else { return }

        let allKeys = defaults.dictionaryRepresentation().keys
        let legacyKeys = allKeys.filter { $0.hasPrefix(legacyLastFiltersKeyPrefix) }

        var migrated = 0
        for key in legacyKeys {
            let sanitized = String(key.dropFirst(legacyLastFiltersKeyPrefix.count))
            guard !sanitized.isEmpty,
                  let data = defaults.data(forKey: key) else {
                defaults.removeObject(forKey: key)
                continue
            }

            let fileURL = filterStateDirectory.appendingPathComponent("\(sanitized).json")
            do {
                try data.write(to: fileURL, options: .atomic)
                migrated += 1
            } catch {
                logger.error("Failed to migrate last filters for \(sanitized): \(error.localizedDescription)")
            }
            defaults.removeObject(forKey: key)
        }

        defaults.removeObject(forKey: legacyKnownFilterKeysKey)
        defaults.set(true, forKey: migrationCompleteKey)

        if migrated > 0 {
            logger.trace("Migrated \(migrated) per-table filter entries to file storage")
        }
    }

    private static func performCompositeKeyMigrationIfNeeded(filterStateDirectory: URL, defaults: UserDefaults) {
        guard !defaults.bool(forKey: compositeKeyMigrationKey) else { return }

        let fileManager = FileManager.default
        if let files = try? fileManager.contentsOfDirectory(
            at: filterStateDirectory,
            includingPropertiesForKeys: nil
        ) {
            for file in files where file.pathExtension == "json" {
                try? fileManager.removeItem(at: file)
            }
        }

        defaults.set(true, forKey: compositeKeyMigrationKey)
    }
}
