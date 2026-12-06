//
//  EditorTabBarToggleTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
private func flatten(_ menu: NSMenu) -> [NSMenuItem] {
    menu.items.flatMap { item -> [NSMenuItem] in
        guard let submenu = item.submenu else { return [item] }
        return [item] + flatten(submenu)
    }
}

extension GlobalStateSuites {
    @Suite(.appSettings { $0.tabs.showTabBar = true })
    @MainActor
    struct EditorTabBarToggleTests {
        private static let size = CGSize(width: 1_200, height: 800)
        private static let toggle = #selector(MainSplitViewController.toggleTabBar(_:))

        // Ordered in, so the content mounts its command actions and the window installs its observers.
        private static func mountedWindow(_ name: String) async throws -> OffscreenConnectionWindow {
            let fixture = try OffscreenConnectionWindow(
                size: size,
                connectedTo: TestFixtures.makeConnection(name: name, type: .mysql)
            )
            fixture.window.orderFront(nil)
            let coordinator = try #require(fixture.workspace.sessionState?.coordinator)
            try await waitUntil {
                fixture.window.contentView?.layoutSubtreeIfNeeded()
                return coordinator.commandActions != nil
            }
            let tabManager = try #require(fixture.workspace.sessionState?.tabManager)
            if tabManager.visibleTabs.isEmpty {
                tabManager.addTab(initialQuery: "SELECT 1")
            }
            try #require(fixture.split.currentPane == .content)
            return fixture
        }

        private static func close(_ fixture: OffscreenConnectionWindow) {
            fixture.window.orderOut(nil)
            fixture.tearDown()
        }

        @Test("The strip shows over a connection holding a single tab")
        func stripShowsWithOneTab() async throws {
            let fixture = try await Self.mountedWindow("One tab strip")
            defer { Self.close(fixture) }
            try #require(fixture.workspace.sessionState?.tabManager.visibleTabs.count == 1)

            #expect(!fixture.split.tabStripAccessory.isHidden)
            #expect(fixture.split.showsEditorTabStrip)
        }

        @Test("Hide Tab Bar hides the strip and Show Tab Bar brings it back")
        func toggleHidesAndShowsTheStrip() async throws {
            let fixture = try await Self.mountedWindow("Tab bar toggle")
            defer { Self.close(fixture) }
            try #require(!fixture.split.tabStripAccessory.isHidden)

            fixture.split.toggleTabBar(nil)

            #expect(!AppSettingsManager.shared.tabs.showTabBar)
            try await waitUntil { fixture.split.tabStripAccessory.isHidden }

            fixture.split.toggleTabBar(nil)

            #expect(AppSettingsManager.shared.tabs.showTabBar)
            try await waitUntil { !fixture.split.tabStripAccessory.isHidden }
        }

        @Test("The View menu item names what the toggle will do")
        func menuTitleFollowsTheSetting() async throws {
            let fixture = try await Self.mountedWindow("Tab bar title")
            defer { Self.close(fixture) }
            let item = NSMenuItem(title: "", action: Self.toggle, keyEquivalent: "")

            #expect(fixture.split.validateMenuItem(item))
            #expect(item.title == String(localized: "Hide Tab Bar"))

            AppSettingsManager.shared.tabs.showTabBar = false

            #expect(fixture.split.validateMenuItem(item))
            #expect(item.title == String(localized: "Show Tab Bar"))
        }

        @Test("A hidden strip leaves Rename Tab with nowhere to type, so it dims")
        func renameFollowsTheStrip() async throws {
            let fixture = try await Self.mountedWindow("Tab bar rename")
            defer { Self.close(fixture) }
            let rename = #selector(MainSplitViewController.renameEditorTab(_:))
            try #require(fixture.split.canRenameSelectedEditorTab)

            #expect(MainSplitViewController.isEnabled(rename, context: fixture.split.menuValidationContext))

            AppSettingsManager.shared.tabs.showTabBar = false

            #expect(!MainSplitViewController.isEnabled(rename, context: fixture.split.menuValidationContext))
        }

        // AppKit adds its own Show Tab Bar to View unless the menu already owns `toggleTabBar:`.
        @Test("View holds one tab bar item, on AppKit's own selector, with no default key")
        func viewHoldsOneTabBarItem() throws {
            let items = flatten(MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: []).bar)
            let tabBarItems = items.filter { $0.action == Self.toggle }
            let titled = items.filter {
                $0.title == String(localized: "Show Tab Bar") || $0.title == String(localized: "Hide Tab Bar")
            }

            #expect(tabBarItems.count == 1)
            #expect(titled.count == 1)
            #expect(Self.toggle == #selector(NSWindow.toggleTabBar(_:)))
            #expect(tabBarItems.first?.keyEquivalent.isEmpty == true)
            #expect(KeyboardSettings.defaultShortcuts[.toggleTabBar] == nil)
            #expect(tabBarItems.first?.identifier == MenuItemFactory.identifier(for: .toggleTabBar))
        }
    }
}
