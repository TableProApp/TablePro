import XCTest

final class SettingsWindowUITests: UITestCase {
    private static let panes: [(id: String, title: String)] = [
        ("appearance", "Appearance"),
        ("notifications", "Notifications"),
        ("editor", "Editor"),
        ("data", "Data"),
        ("keyboard", "Keyboard"),
        ("connections", "Connections"),
        ("ai", "AI"),
        ("plugins", "Plugins"),
        ("sync", "Sync"),
        ("account", "Account"),
        ("general", "General"),
    ]

    // One launch for the whole walk: the UI plan pays for every launch.
    func testEveryPaneTitlesTheWindowAndHistoryWalksBack() throws {
        let app = try launchApp()
        let settings = openSettings(in: app)

        XCTAssertTrue(
            waitForPredicate(timeout: 5) { settings.title == "General" },
            "A new sandbox opens Settings on General, the window is titled \(settings.title)"
        )
        let list = settings.tables.matching(identifier: "settings-sidebar").firstMatch
        XCTAssertTrue(
            waitForPredicate(timeout: 5) { self.holdsKeyboardFocus(list) },
            "The sidebar list must hold the keyboard when Settings opens"
        )
        XCTAssertFalse(
            holdsKeyboardFocus(settings.searchFields.matching(identifier: "settings-sidebar-search").firstMatch),
            "The sidebar search must not take focus when Settings opens"
        )
        attachScreenshot(of: settings, named: "settings-general")

        let back = settingsNavigationButton("Back", in: settings)
        let forward = settingsNavigationButton("Forward", in: settings)
        XCTAssertTrue(back.waitToExist(timeout: 5), "The toolbar must carry Back")
        XCTAssertFalse(back.isEnabled, "Back has nothing to return to on a fresh window")

        for pane in Self.panes {
            selectSettingsPane(pane.id, in: settings)
            XCTAssertTrue(
                waitForPredicate(timeout: 5) { settings.title == pane.title },
                "Picking \(pane.id) must title the window \(pane.title), it is \(settings.title)"
            )
            attachScreenshot(of: settings, named: "settings-\(pane.id)")
        }
        XCTAssertTrue(back.isEnabled, "A sidebar switch must enable Back")

        back.click()
        XCTAssertTrue(waitForPredicate(timeout: 5) { settings.title == "Account" }, "Back must return to Account")
        XCTAssertTrue(waitForPredicate(timeout: 5) { forward.isEnabled }, "Back must enable Forward")

        // View > Back and View > Forward, through their default key equivalents.
        settings.typeKey("[", modifierFlags: [.command, .control])
        XCTAssertTrue(waitForPredicate(timeout: 5) { settings.title == "Sync" }, "View > Back must return to Sync")
        settings.typeKey("]", modifierFlags: [.command, .control])
        XCTAssertTrue(waitForPredicate(timeout: 5) { settings.title == "Account" }, "View > Forward must return to Account")
    }

    // The sidebar search lists a matching row under its pane; picking it opens the pane and lands on the row.
    func testSearchingForARowOpensItsPaneOnThatRow() throws {
        let app = try launchApp()
        let settings = openSettings(in: app)
        let search = settings.searchFields.matching(identifier: "settings-sidebar-search").firstMatch
        // An AppKit search field's accessibility hit test lands on an ancestor, never the field, so XCUITest never
        // reads it as hittable; the keyboard reaches it the way the other filter tests reach theirs.
        app.typeShortcut(.focusSidebarFilter)
        XCTAssertTrue(
            waitForPredicate(timeout: 5) { self.holdsKeyboardFocus(search) },
            "Focus Sidebar Filter must put the keyboard in the sidebar search"
        )
        app.typeText("show partitions")

        let result = settings.descendants(matching: .any).matching(identifier: "settings-sidebar-row-general.show-partitions").firstMatch
        XCTAssertTrue(waitUntilHittable(result, timeout: 5), "Search must list the Show partitions row under General")
        result.click()

        XCTAssertTrue(waitForPredicate(timeout: 5) { settings.title == "General" }, "The row's pane must open")
        let toggle = settings.descendants(matching: .any).matching(identifier: "show-partitions-toggle").firstMatch
        XCTAssertTrue(waitUntilHittable(toggle, timeout: 5), "The pane must scroll the found row into view")
    }
}
