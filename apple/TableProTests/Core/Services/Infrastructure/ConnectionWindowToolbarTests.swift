//
//  ConnectionWindowToolbarTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import Testing

@MainActor
internal struct ConnectionWindowToolbarTests {
    private static let pinnedWindowSize = CGSize(width: 1_512, height: 861)

    // Save is not here: with nothing staged it leaves the titlebar.
    private static let buttonActions: [(NSToolbarItem.Identifier, String)] = [
        (.toggleSidebar, "toggleSidebar:"),
        (MainWindowToolbar.inspector, "toggleInspector:"),
    ]

    @Test("The default toolbar draws its controls in the titlebar, the activity area and the view switcher among them")
    func defaultToolbarDrawsItsControls() throws {
        let fixture = try makeFixture(named: "Default toolbar")
        defer { fixture.tearDown() }
        let toolbar = try #require(fixture.window.toolbar)

        #expect(toolbar.items.map(\.itemIdentifier) == MainWindowToolbar.defaultItemIdentifiers)
        #expect(item(MainWindowToolbar.activity, in: toolbar) is ToolbarActivityItem)
        #expect(item(MainWindowToolbar.viewSwitcher, in: toolbar)?.view is NSSegmentedControl)
        #expect(!toolbar.items.contains { $0 is NSMenuToolbarItem }, "The Actions pull-down is gone")

        let drawn = Set((toolbar.visibleItems ?? []).map(\.itemIdentifier))
        for (identifier, action) in Self.buttonActions {
            #expect(drawn.contains(identifier), "\(identifier.rawValue) went to the overflow menu")
            #expect(drawnControl(sending: action, in: fixture) != nil, "\(identifier.rawValue) is not in the titlebar")
        }
        #expect(drawn.contains(MainWindowToolbar.activity), "The activity area went to the overflow menu")

        if #available(macOS 15.0, *) {
            let expected = ToolbarContextResolver.visibility(for: fixture.toolbarOwner.currentVisibilityKey()).hidden
            let hidden = Set(toolbar.items.filter { $0.isHidden }.map(\.itemIdentifier))
            // Who has paid decides Support TablePro, not the tab.
            #expect(hidden.subtracting([MainWindowToolbar.supportTablePro]) == expected)
            #expect(hidden.contains(MainWindowToolbar.supportTablePro) == !FeatureAccess.shared.showsSupportPrompt)
            #expect(hidden.isDisjoint(with: drawn))
            #expect(hidden.contains(MainWindowToolbar.saveChanges), "Save stood with nothing to save")
        }
    }

    @available(macOS 15.0, *)
    @Test("A staged change draws the commit control in the titlebar, and saving it takes the control away")
    func stagedChangeDrawsTheCommitControl() async throws {
        let fixture = try makeFixture(named: "Staged change")
        defer { fixture.tearDown() }
        let coordinator = try #require(fixture.workspace.sessionState?.coordinator)
        #expect(drawnControl(sending: "performSaveChanges:", in: fixture) == nil)

        coordinator.toolbarState.pendingChange = .data
        #expect(
            await settle(fixture) { drawnControl(sending: "performSaveChanges:", in: fixture) != nil },
            "A staged change never brought Save into the titlebar"
        )

        coordinator.toolbarState.pendingChange = nil
        #expect(
            await settle(fixture) { drawnControl(sending: "performSaveChanges:", in: fixture) == nil },
            "Save stayed after the change was saved"
        )
    }

    @available(macOS 15.0, *)
    @Test("Run and Stop leave the titlebar on a Create Table tab, and the commit control takes its verb")
    func runLeavesTheToolbarOnACreateTableTab() async throws {
        let fixture = try makeFixture(named: "Create table toolbar")
        defer { fixture.tearDown() }
        let toolbar = try #require(fixture.window.toolbar)
        let run = try #require(item(MainWindowToolbar.run, in: toolbar))
        let stop = try #require(item(MainWindowToolbar.stop, in: toolbar))
        let commit = try #require(item(MainWindowToolbar.saveChanges, in: toolbar))

        fixture.workspace.open(EditorTabPayload(connectionId: fixture.workspace.connectionId, intent: .newEmptyTab))
        #expect(
            await settle(fixture) { fixture.toolbarOwner.currentVisibilityKey().tabKind == .query && !run.isHidden },
            "The toolbar never followed the query tab"
        )
        #expect(!stop.isHidden, "A query tab shows Run and Stop, or their absence below would prove nothing")
        #expect(commit.label == String(localized: "Save Changes"))
        #expect(drawnControl(sending: "performRun:", in: fixture) != nil)

        fixture.workspace.open(EditorTabPayload(connectionId: fixture.workspace.connectionId, tabType: .createTable))
        #expect(
            await settle(fixture) { run.isHidden && stop.isHidden && drawnControl(sending: "performRun:", in: fixture) == nil },
            "A definition has nothing to run, so Run and Stop leave the titlebar"
        )
        #expect(commit.label == String(localized: "Create Table"), "The commit control names the tab's verb")
        #expect(drawnControl(sending: "performSaveChanges:", in: fixture) != nil)
    }

    private func makeFixture(named name: String) throws -> OffscreenConnectionWindow {
        let fixture = try OffscreenConnectionWindow(
            size: Self.pinnedWindowSize,
            connectedTo: TestFixtures.makeConnection(name: name, type: .sqlite)
        )
        #expect(fixture.window.frame.size == Self.pinnedWindowSize)
        #expect(fixture.toolbarOwner.coordinator === fixture.workspace.sessionState?.coordinator)
        return fixture
    }

    private func item(_ identifier: NSToolbarItem.Identifier, in toolbar: NSToolbar) -> NSToolbarItem? {
        toolbar.items.first { $0.itemIdentifier == identifier }
    }

    private func drawnControl(sending action: String, in fixture: OffscreenConnectionWindow) -> NSControl? {
        guard let frame = fixture.themeFrame else { return nil }
        let bounds = fixture.window.frame.size
        return Self.firstControl(in: frame) { control in
            guard control.action.map(NSStringFromSelector) == action,
                  !control.isHiddenOrHasHiddenAncestor else { return false }
            let placed = control.convert(control.bounds, to: nil)
            return placed.minX >= 0 && placed.maxX <= bounds.width && placed.maxY <= bounds.height
        }
    }

    private static func firstControl(in view: NSView, where matches: (NSControl) -> Bool) -> NSControl? {
        if let control = view as? NSControl, matches(control) { return control }
        for subview in view.subviews {
            if let found = firstControl(in: subview, where: matches) { return found }
        }
        return nil
    }

    private func settle(_ fixture: OffscreenConnectionWindow, until condition: () -> Bool) async -> Bool {
        for _ in 0 ..< 150 {
            fixture.window.layoutIfNeeded()
            if condition() { return true }
            try? await Task.sleep(for: .milliseconds(20))
        }
        return condition()
    }
}
