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

    @Test("The tab bar is shown by default")
    func shownByDefault() {
        #expect(TabSettings.default.showTabBar)
        #expect(TabSettings().showTabBar)
    }

    @Test("Tab settings saved before the tab bar setting existed show the tab bar")
    func missingKeyDecodesAsShown() throws {
        let decoded = try JSONDecoder().decode(TabSettings.self, from: Data(#"{"enablePreviewTabs":false}"#.utf8))

        #expect(decoded.showTabBar)
        #expect(!decoded.enablePreviewTabs)
    }

    @Test("A hidden tab bar survives the settings store and a relaunch")
    func hiddenTabBarPersists() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let defaults = try pool.make().defaults
        let manager = makeManager(defaults: defaults)

        manager.tabs.showTabBar = false

        #expect(AppSettingsStorage(userDefaults: defaults).loadTabs().showTabBar == false)
        #expect(makeManager(defaults: defaults).tabs.showTabBar == false)
        #expect(manager.tabs.enablePreviewTabs == TabSettings.default.enablePreviewTabs)
    }

    @Test("Only a change of the tab bar setting tells the windows")
    func onlyTheTabBarSettingPostsTheChange() throws {
        defer { try? FileManager.default.removeItem(at: root) }
        let events = AppEvents()
        let manager = makeManager(defaults: try pool.make().defaults, appEvents: events)
        var posts = 0
        let subscription = events.editorTabBarVisibilityChanged.sink { posts += 1 }
        defer { subscription.cancel() }

        manager.tabs.enablePreviewTabs.toggle()
        #expect(posts == 0)

        manager.tabs.showTabBar = false
        #expect(posts == 1)

        manager.tabs.showTabBar = false
        #expect(posts == 1)

        manager.tabs.showTabBar = true
        #expect(posts == 2)
    }
}
