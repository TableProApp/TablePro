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
    @Suite(.appSettings { $0.tabs.alwaysShowTabBar = false })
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
            try #require(tabManager.visibleTabs.count == 1)
            return fixture
        }

        private static func close(_ fixture: OffscreenConnectionWindow) {
            fixture.window.orderOut(nil)
            fixture.tearDown()
        }

        @Test("One tab shows no tab bar, so content starts under the toolbar")
        func oneTabHidesTheBar() async throws {
            let fixture = try await Self.mountedWindow("One tab bar")
            defer { Self.close(fixture) }

            #expect(!fixture.split.showsEditorTabStrip)
            try await waitUntil { fixture.split.tabBarHost.isHidden }
        }

        @Test("A second tab shows the bar, and closing it hides the bar again")
        func secondTabShowsTheBar() async throws {
            let fixture = try await Self.mountedWindow("Two tab bar")
            defer { Self.close(fixture) }
            let tabManager = try #require(fixture.workspace.sessionState?.tabManager)

            tabManager.addTab(initialQuery: "SELECT 2")

            #expect(fixture.split.showsEditorTabStrip)
            try await waitUntil { !fixture.split.tabBarHost.isHidden }

            let second = try #require(tabManager.visibleTabs.last?.id)
            tabManager.closeTab(id: second)

            try await waitUntil { fixture.split.tabBarHost.isHidden }
        }

        @Test("Always Show Tab Bar shows the bar over one tab, and turning it off hides it")
        func alwaysShowKeepsTheBar() async throws {
            let fixture = try await Self.mountedWindow("Always show bar")
            defer { Self.close(fixture) }
            try await waitUntil { fixture.split.tabBarHost.isHidden }

            fixture.split.toggleTabBar(nil)

            #expect(AppSettingsManager.shared.tabs.alwaysShowTabBar)
            try await waitUntil { !fixture.split.tabBarHost.isHidden }

            fixture.split.toggleTabBar(nil)

            #expect(!AppSettingsManager.shared.tabs.alwaysShowTabBar)
            try await waitUntil { fixture.split.tabBarHost.isHidden }
        }

        @Test("The View menu item is Always Show Tab Bar, checked while the setting is on")
        func menuItemIsACheckmark() async throws {
            let fixture = try await Self.mountedWindow("Tab bar checkmark")
            defer { Self.close(fixture) }
            let item = NSMenuItem(title: "Show Tab Bar", action: Self.toggle, keyEquivalent: "")

            #expect(fixture.split.validateMenuItem(item))
            #expect(item.title == String(localized: "Always Show Tab Bar"))
            #expect(item.state == .off)

            AppSettingsManager.shared.tabs.alwaysShowTabBar = true

            #expect(fixture.split.validateMenuItem(item))
            #expect(item.title == String(localized: "Always Show Tab Bar"))
            #expect(item.state == .on)
        }

        @Test("Rename Tab over a lone tab shows the bar for the edit and hides it once the edit ends")
        func renameShowsTheBarForTheEdit() async throws {
            let fixture = try await Self.mountedWindow("Tab bar rename")
            defer { Self.close(fixture) }
            let rename = #selector(MainSplitViewController.renameEditorTab(_:))
            let strip = fixture.workspace.panes.tabStrip.stripView
            try #require(fixture.split.canRenameSelectedEditorTab)
            try await waitUntil { fixture.split.tabBarHost.isHidden }

            #expect(MainSplitViewController.isEnabled(rename, context: fixture.split.menuValidationContext))

            fixture.split.renameEditorTab(nil)
            #expect(strip.isRenaming)
            try await waitUntil { !fixture.split.tabBarHost.isHidden }

            strip.endRename(commit: false)
            try await waitUntil { fixture.split.tabBarHost.isHidden }
            #expect(fixture.split.tabBarHolds.isEmpty)
        }

        @Test("A tab dragged over another window of its connection shows that window's bar until it leaves")
        func dragShowsTheBarUnderIt() async throws {
            let fixture = try await Self.mountedWindow("Tab bar drag")
            defer { Self.close(fixture) }
            let connectionId = fixture.workspace.connectionId
            try await waitUntil { fixture.split.tabBarHost.isHidden }
            let frame = fixture.window.frame
            let inside = NSPoint(x: frame.midX, y: frame.midY)

            MainSplitViewController.holdTabBarUnderDrag(ofTabFrom: UUID(), at: inside)
            #expect(fixture.split.tabBarHolds.isEmpty)

            MainSplitViewController.holdTabBarUnderDrag(ofTabFrom: connectionId, at: inside)
            // Another window can sit over the offscreen one, and then nothing here is under the drag.
            guard fixture.split.tabBarHolds == [.drag] else { return }
            try await waitUntil { !fixture.split.tabBarHost.isHidden }

            MainSplitViewController.holdTabBarUnderDrag(ofTabFrom: connectionId, at: nil)
            #expect(fixture.split.tabBarHolds.isEmpty)
            try await waitUntil { fixture.split.tabBarHost.isHidden }
        }

        @Test("Keep Tab Open keeps a lone preview tab while the bar is hidden")
        func keepTabOpenWithTheBarHidden() async throws {
            let fixture = try await Self.mountedWindow("Keep tab open")
            defer { Self.close(fixture) }
            let keep = #selector(MainSplitViewController.keepEditorTabOpen(_:))
            let tabManager = try #require(fixture.workspace.sessionState?.tabManager)
            let id = try #require(tabManager.selectedTab?.id)
            #expect(!MainSplitViewController.isEnabled(keep, context: fixture.split.menuValidationContext))

            let index = try #require(tabManager.tabs.firstIndex { $0.id == id })
            tabManager.tabs[index].isPreview = true
            try #require(!fixture.split.showsEditorTabStrip)
            #expect(MainSplitViewController.isEnabled(keep, context: fixture.split.menuValidationContext))

            fixture.split.keepEditorTabOpen(nil)

            #expect(tabManager.tabs.first { $0.id == id }?.isPreview == false)
            #expect(!MainSplitViewController.isEnabled(keep, context: fixture.split.menuValidationContext))
        }

        // AppKit adds its own Show Tab Bar to View unless the menu already owns `toggleTabBar:`.
        @Test("View holds one tab bar item, on AppKit's own selector, with no default key")
        func viewHoldsOneTabBarItem() throws {
            let items = flatten(MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: []).bar)
            let tabBarItems = items.filter { $0.action == Self.toggle }
            let titled = items.filter { $0.title == String(localized: "Always Show Tab Bar") }

            #expect(tabBarItems.count == 1)
            #expect(titled.count == 1)
            #expect(Self.toggle == #selector(NSWindow.toggleTabBar(_:)))
            #expect(tabBarItems.first?.keyEquivalent.isEmpty == true)
            #expect(KeyboardSettings.defaultShortcuts[.toggleTabBar] == nil)
            #expect(tabBarItems.first?.identifier == MenuItemFactory.identifier(for: .toggleTabBar))
        }
    }
}
