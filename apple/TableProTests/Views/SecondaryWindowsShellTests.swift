//
//  SecondaryWindowsShellTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProFFI
import Testing

@MainActor
struct SecondaryWindowsShellTests {
    private func flatten(_ menu: NSMenu) -> [NSMenuItem] {
        menu.items.flatMap { item -> [NSMenuItem] in
            guard let submenu = item.submenu else { return [item] }
            return [item] + flatten(submenu)
        }
    }

    @Test("The data file and Compare & Sync windows take the secondary shell: full-size content, unified toolbar")
    func windowsOnTheShell() throws {
        let dataFile = DataFileWindowController(document: DataFileDocument())
        let dataFileWindow = try #require(dataFile.window)
        let compare = CompareSyncWindowController.makeWindow()
        defer {
            dataFileWindow.contentViewController = nil
            dataFileWindow.delegate = nil
        }
        for window in [dataFileWindow, compare] {
            #expect(window.styleMask.contains(.fullSizeContentView))
            #expect(window.toolbarStyle == .unified)
            #expect(window is ContentWindow)
        }
    }

    @Test("Compare & Sync opens at its own size, not at the size of what it holds")
    func compareKeepsItsSize() {
        let window = CompareSyncWindowController.makeWindow()
        let size = window.contentLayoutRect.size
        let content = NSViewController()
        content.view = NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        CompareSyncWindowController.install(content, in: window)
        #expect(window.contentLayoutRect.size == size)
    }

    @Test("Compare & Sync shows Compare until a comparison finds differences it can write, then Apply…")
    func comparePrimaryAction() {
        let now = Date()
        #expect(CompareSyncPrimaryAction.resolve(lastAction: .none, canApply: true) == .compare)
        #expect(CompareSyncPrimaryAction.resolve(lastAction: .compared(now, differences: 0), canApply: true) == .compare)
        #expect(CompareSyncPrimaryAction.resolve(lastAction: .compared(now, differences: 3), canApply: false) == .compare)
        #expect(CompareSyncPrimaryAction.resolve(lastAction: .compared(now, differences: 3), canApply: true) == .apply)
        #expect(CompareSyncPrimaryAction.resolve(
            lastAction: .applied(now, target: "shop", statements: 3),
            canApply: true
        ) == .compare)
    }

    @Test("The commands that left the Compare toolbar are in Database > Compare, with the grouping checked")
    func compareMenuHoldsTheMovedCommands() throws {
        let bar = MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: [.compareSync]).bar
        let database = try #require(bar.items.first { $0.identifier == DatabaseMenuBuilder.identifier }?.submenu)
        let compare = try #require(database.items.first { $0.identifier == DatabaseMenuBuilder.compareIdentifier }?.submenu)
        let titles = flatten(compare).map { $0.title }
        for title in [
            String(localized: "Generate Script"),
            String(localized: "Comparison Options…"),
            String(localized: "Group Results By"),
            String(localized: "Saved Comparisons"),
            String(localized: "Save Comparison…"),
        ] {
            #expect(titles.contains(title), "\(title) is missing from Database > Compare")
        }
        let grouping = flatten(compare).filter { $0.action == #selector(CompareSyncWindowController.groupByChosen(_:)) }
        #expect(grouping.count == CompareGrouping.allCases.count)
    }

    @Test("Saved Comparisons with no Compare window in front says there is nothing to load")
    func savedComparisonsWithoutAWindow() {
        let menu = NSMenu()
        CompareSavedComparisonsMenu.shared.menuNeedsUpdate(menu)
        #expect(menu.items.count == 1)
        #expect(menu.items.first?.isEnabled == false)
    }

    @Test("The Support window is titled as the menu item and the links that open it")
    func supportWindowTitle() {
        #expect(SupportWindowController.windowTitle == String(localized: "Support TablePro"))
    }

    @Test("License text joins its wrapped lines into paragraphs and keeps list items and blank lines")
    func licenseReflow() {
        let text = """
        Permission is hereby granted, free of charge,
        to any person obtaining a copy.

        1. Redistributions of source code must retain
           the above copyright notice.
        2. Neither the name of the copyright holder.
        - a dash item
        """
        let reflowed = AcknowledgementsText.reflowed(text)
        #expect(reflowed == """
        Permission is hereby granted, free of charge, to any person obtaining a copy.

        1. Redistributions of source code must retain the above copyright notice.
        2. Neither the name of the copyright holder.
        - a dash item
        """)
    }

    @Test("A vendored copy's provenance note is not shown as its version")
    func licenseVersion() {
        #expect(AcknowledgementsText.displayVersion("1.4.2") == "1.4.2")
        #expect(AcknowledgementsText.displayVersion("vendored at 1fa4d3c3f, 2026-03; see ORIGIN.md") == nil)
        #expect(AcknowledgementsText.displayVersion(" ") == nil)
    }

    @Test("The Keyboard pane's Customized scope lists only the shortcuts changed from their default")
    func keyboardCustomizedScope() throws {
        let all = ShortcutAction.settingsSections(matching: "", in: KeyboardSettings(), enabledModules: [], scope: .all)
        let firstAction = try #require(all.flatMap { $0.actions }.first { KeyboardSettings().boundKey(for: $0) != nil })
        #expect(ShortcutAction.settingsSections(matching: "", in: KeyboardSettings(), enabledModules: [], scope: .customized).isEmpty)

        let customized = KeyboardSettings().clearing(firstAction)
        let sections = ShortcutAction.settingsSections(matching: "", in: customized, enabledModules: [], scope: .customized)
        #expect(sections.flatMap { $0.actions } == [firstAction])
    }

    @Test("Another device's request has no default: Return approves nothing and Not Now takes Escape")
    func approvalRequestKeys() throws {
        let request = FakeAccountKeyFlows.request("request-1", name: "Windows PC", platform: "windows", requestedAtUs: 0)
        let alert = ApprovalRequestAlert.alert(for: request)
        #expect(alert.buttons.map { $0.title } == [String(localized: "Approve…"), String(localized: "Not Now")])
        #expect(alert.buttons.allSatisfy { $0.keyEquivalent != "\r" })
        #expect(alert.buttons.last?.keyEquivalent == "\u{1B}")
    }

    @Test("A publish that went through with a reservation is a notice under the Team Library header, not an alert")
    func teamLibraryNotice() async {
        TeamLibraryPublishNotice.shared.message = nil
        defer { TeamLibraryPublishNotice.shared.message = nil }
        await TeamLibraryPublishing.present(.finished(.queued(.offline))) {}
        #expect(TeamLibraryPublishNotice.shared.message?.title == String(localized: "Not Published Yet"))
        await TeamLibraryPublishing.present(.finished(.published(1))) {}
        #expect(TeamLibraryPublishNotice.shared.message == nil)
    }
}
