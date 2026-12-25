//
//  TabBarSettingTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import Testing

@MainActor
struct TabBarSettingTests {
    private let pool = EphemeralDefaultsPool()
    private let root = FileManager.default.temporaryDirectory
        .appendingPathComponent("TabBarSettingTests-\(UUID().uuidString)", isDirectory: true)

    private func makeManager(defaults: UserDefaults, appEvents: AppEvents = AppEvents()) -> AppSettingsManager {
        let tracker = SyncJournalRecorder()
        let catalog = ThemeCatalog(
            userDirectory: root.appendingPathComponent("Themes", isDirectory: true),
            bundleDirectory: nil,
            fileTrash: .folder(root.appendingPathComponent("Trash", isDirectory: true)),
            syncJournal: tracker.journal
        )
        return AppSettingsManager(
            storage: AppSettingsStorage(userDefaults: defaults),
            themeEngine: ThemeEngine(catalog: catalog),
            syncJournal: tracker.journal,
            appEvents: appEvents,
            passwordSyncDefaults: defaults,
            switchSync: { _ in },
            changeSyncCategories: {}
        )
    }

    @Test("Always Show Tab Bar is off by default, so one tab shows no bar")
    func offByDefault() {
        #expect(!TabSettings.default.alwaysShowTabBar)
        #expect(!TabSettings().alwaysShowTabBar)
    }

    // The old key meant the bar was on, which every install had; read as Always Show it would pin the bar for everyone.
    @Test("Settings saved with the old Show Tab Bar key leave Always Show off")
    func oldKeyIsNotRead() throws {
        let json = #"{"tableClickAction":"selectOnly","showTabBar":true}"#
        let decoded = try JSONDecoder().decode(TabSettings.self, from: Data(json.utf8))

        #expect(!decoded.alwaysShowTabBar)
        #expect(decoded.tableClickAction == .selectOnly)
    }

    @Test("Always Show Tab Bar survives the settings store and a relaunch")
    func alwaysShowPersists() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let defaults = try pool.make().defaults
        let manager = makeManager(defaults: defaults)

        manager.tabs.alwaysShowTabBar = true

        #expect(AppSettingsStorage(userDefaults: defaults).loadTabs().alwaysShowTabBar)
        #expect(makeManager(defaults: defaults).tabs.alwaysShowTabBar)
        #expect(manager.tabs.tableClickAction == TabSettings.default.tableClickAction)
    }

    @Test("Only a change of Always Show Tab Bar tells the windows")
    func onlyTheTabBarSettingPostsTheChange() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let events = AppEvents()
        let manager = makeManager(defaults: try pool.make().defaults, appEvents: events)
        var posts = 0
        let subscription = events.editorTabBarVisibilityChanged.sink { posts += 1 }
        defer { subscription.cancel() }

        manager.tabs.tableClickAction = .selectOnly
        #expect(posts == 0)

        manager.tabs.alwaysShowTabBar = true
        #expect(posts == 1)

        manager.tabs.alwaysShowTabBar = true
        #expect(posts == 1)

        manager.tabs.alwaysShowTabBar = false
        #expect(posts == 2)
    }
}
