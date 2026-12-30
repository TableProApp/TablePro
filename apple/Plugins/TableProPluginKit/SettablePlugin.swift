//
//  SettablePlugin.swift
//  TableProPluginKit
//

import Foundation
import SwiftUI

/// Type-erased witness for runtime discovery (needed because SettablePlugin has associated type).
public protocol SettablePluginDiscoverable: AnyObject {
    @MainActor
    func settingsView() -> AnyView?
    func snapshotSettingsData() -> Data?
    func restoreSettingsData(_ data: Data)
    func resetSettingsToDefaults()
}

public extension SettablePluginDiscoverable {
    func snapshotSettingsData() -> Data? { nil }

    func restoreSettingsData(_ data: Data) {}

    func resetSettingsToDefaults() {}
}

/// Opt-in protocol for plugins with user-configurable settings.
public protocol SettablePlugin: SettablePluginDiscoverable {
    associatedtype Settings: Codable & Equatable

    /// ID for namespaced UserDefaults keys (matches existing pluginId values).
    static var settingsStorageId: String { get }

    /// Current settings. Must be a stored var with `didSet { saveSettings() }`.
    var settings: Settings { get set }
}

public extension SettablePlugin {
    @MainActor
    func settingsView() -> AnyView? { nil }

    func snapshotSettingsData() -> Data? {
        try? JSONEncoder().encode(settings)
    }

    func restoreSettingsData(_ data: Data) {
        guard let restored = try? JSONDecoder().decode(Settings.self, from: data) else { return }
        settings = restored
    }

    func loadSettings() {
        let storage = PluginSettingsStorage(pluginId: Self.settingsStorageId)
        if let saved = storage.load(Settings.self) {
            settings = saved
        }
    }

    func saveSettings() {
        let storage = PluginSettingsStorage(pluginId: Self.settingsStorageId)
        storage.save(settings)
    }
}

private struct ExportListsDatabaseObjectsKey: EnvironmentKey {
    static let defaultValue = true
}

public extension EnvironmentValues {
    /// False when an export dialog writes a single result set rather than picking database objects.
    var exportListsDatabaseObjects: Bool {
        get { self[ExportListsDatabaseObjectsKey.self] }
        set { self[ExportListsDatabaseObjectsKey.self] = newValue }
    }
}

/// Task-scoped overrides for a single export run (safe across concurrent windows without mutating plugin settings).
public enum PluginExportContext {
    /// True when exporting to the clipboard: text formats emit UTF-8 without a byte order mark.
    @TaskLocal public static var prefersUnicodeText = false
    /// False when exporting a single result or query rather than a multi-table dump.
    @TaskLocal public static var allowsConsistentSnapshot = true
}
