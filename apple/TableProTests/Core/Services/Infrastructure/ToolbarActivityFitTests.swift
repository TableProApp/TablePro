//
//  ToolbarActivityFitTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

extension GlobalStateSuites {
    // A 1280 pt window with the connections rail and the sidebar open, where the activity area once went to the overflow menu.
    @MainActor
    struct ToolbarActivityFitTests {
        private static let windowSize = CGSize(width: 1_280, height: 780)

        @Test(
            "The activity area stays in the titlebar of a 1280 pt window beside the rail",
            .appSettings { $0.general.showWorkspaceRail = true },
            arguments: [TabType.query, .table]
        )
        func activityFitsBesideTheRail(tabKind: TabType) async throws {
            let fixture = try OffscreenConnectionWindow(
                size: Self.windowSize,
                connectedTo: TestFixtures.makeConnection(
                    name: "Activity fit",
                    database: "billing_production_replica",
                    type: .sqlite
                )
            )
            defer { fixture.tearDown() }
            let toolbar = try #require(fixture.window.toolbar)
            let coordinator = try #require(fixture.workspace.sessionState?.coordinator)

            fixture.split.applyRailVisibility(workspaceCount: 2)
            let tab = QueryTab(title: "users", query: "SELECT * FROM users", tabType: tabKind, tableName: "users")
            coordinator.tabManager.tabs.append(tab)
            coordinator.tabManager.selectedTabId = tab.id

            try? await waitUntil(timeout: .seconds(3)) {
                fixture.window.layoutIfNeeded()
                return fixture.split.isWorkspaceRailVisible
                    && fixture.toolbarOwner.currentVisibilityKey().tabKind == tabKind
                    && Self.drawn(in: toolbar).contains(MainWindowToolbar.activity)
            }

            #expect(fixture.window.frame.width == Self.windowSize.width)
            #expect(fixture.split.isWorkspaceRailVisible, "The rail never showed, so the width below proves nothing")
            #expect(!fixture.split.isSidebarCollapsed)
            #expect(
                Self.drawn(in: toolbar).contains(MainWindowToolbar.activity),
                "The activity area went to the overflow menu: \(Self.widths(in: fixture, toolbar: toolbar))"
            )
        }

        private static func drawn(in toolbar: NSToolbar) -> Set<NSToolbarItem.Identifier> {
            Set((toolbar.visibleItems ?? []).map(\.itemIdentifier))
        }

        private static func widths(in fixture: OffscreenConnectionWindow, toolbar: NSToolbar) -> String {
            let detail = fixture.split.splitViewItems.first { $0.behavior == .default }?.viewController.view.frame.width ?? 0
            let sidebar = fixture.split.sidebarSplitItem.viewController.view.frame.width
            let activity = toolbar.items.first { $0.itemIdentifier == MainWindowToolbar.activity }?.view
            let shown = (toolbar.visibleItems ?? []).map(\.itemIdentifier.rawValue).joined(separator: ", ")
            return "sidebar \(sidebar) pt, detail \(detail) pt, activity \(activity?.frame.width ?? -1) pt "
                + "(fits in \(activity?.fittingSize.width ?? -1) pt), drawn: \(shown)"
        }
    }
}
