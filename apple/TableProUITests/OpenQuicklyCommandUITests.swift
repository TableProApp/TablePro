import XCTest

final class OpenQuicklyCommandUITests: UITestCase {
    // A segment has no identifier of its own; `containers` is titled Databases.
    private static let scopeTitles = ["All", "Tables", "Databases", "Queries", "Connections"]

    func testOpenQuicklyFindsScopesAndOpensATable() throws {
        let launch = try launchWithFixture()
        let app = launch.app
        let window = launch.window

        app.typeShortcut(.openQuickly)
        let panel = switcherPanel(in: app)
        let searchField = panel.textFields["quick-switcher-search-field"]
        XCTAssertTrue(searchField.waitToExist(timeout: 15), "Cmd+Shift+O must open the panel")

        // The scopes used to leave the view tree once a result was listed, so they are checked while typing.
        // A tab group on macOS 27, where the switcher takes the tabs role, and a radio group before it.
        let scopes = panel.descendants(matching: .any)["quick-switcher-scope-picker"].firstMatch
        XCTAssertTrue(scopes.waitToExist(timeout: 10))
        XCTAssertTrue(isSelected(switcherSegment("All", in: scopes)), "The panel opens in the All scope")
        searchField.typeText("a")
        XCTAssertTrue(result("album", in: panel).waitToExist(timeout: 10), "Typing must list matching tables")
        for title in Self.scopeTitles {
            XCTAssertTrue(
                waitUntilHittable(switcherSegment(title, in: scopes), timeout: 5),
                "The \(title) scope must stay clickable once results are listed"
            )
        }

        app.typeKey("3", modifierFlags: .command)
        XCTAssertTrue(
            waitForPredicate(timeout: 5) { self.isSelected(self.switcherSegment("Databases", in: scopes)) },
            "Command-3 picks the third scope"
        )
        switcherSegment("Tables", in: scopes).click()
        XCTAssertTrue(waitForPredicate(timeout: 5) { self.isSelected(self.switcherSegment("Tables", in: scopes)) })
        // Typed at the application: `typeText` on the field would focus it first and hide a lost focus.
        app.typeText("lbum")
        XCTAssertTrue(
            waitForPredicate(timeout: 5) { (searchField.value as? String) == "album" },
            "A scope click must leave the keyboard in the search field"
        )

        // #1490: the first Escape clears a typed query, the second dismisses.
        app.typeKey(.escape, modifierFlags: [])
        XCTAssertTrue(
            waitForPredicate(timeout: 5) { ((searchField.value as? String) ?? "").isEmpty },
            "The first Escape clears the query"
        )
        XCTAssertTrue(searchField.exists, "The first Escape must not dismiss the panel")
        app.typeKey(.escape, modifierFlags: [])
        XCTAssertTrue(searchField.waitForNonExistence(timeout: 5), "The second Escape dismisses the panel")

        app.typeShortcut(.openQuickly)
        XCTAssertTrue(searchField.waitToExist(timeout: 15))
        XCTAssertTrue(
            isSelected(switcherSegment("All", in: scopes)),
            "A reopened panel must not inherit the scope the last one was left in"
        )
        // The field editor branches on the raw string, so spaces alone are still something to clear.
        searchField.typeText(" ")
        app.typeKey(.escape, modifierFlags: [])
        XCTAssertTrue(waitForPredicate(timeout: 5) { ((searchField.value as? String) ?? "").isEmpty })
        XCTAssertTrue(searchField.exists, "Escape clears the spaces, it does not dismiss")

        searchField.typeText("album")
        XCTAssertTrue(result("album", in: panel).waitToExist(timeout: 10))
        searchField.typeKey(.return, modifierFlags: .command)
        XCTAssertTrue(searchField.waitForNonExistence(timeout: 5), "Cmd+Return must commit and close the panel")
        XCTAssertTrue(editorTabs(titled: "album", in: window).firstMatch.waitToExist(timeout: 10), "Cmd+Return opens a new tab")

        app.typeShortcut(.openQuickly)
        XCTAssertTrue(searchField.waitToExist(timeout: 10))
        searchField.typeText("artist")
        XCTAssertTrue(result("artist", in: panel).waitToExist(timeout: 10))
        searchField.typeKey(.return, modifierFlags: .option)
        XCTAssertTrue(searchField.waitForNonExistence(timeout: 5))
        XCTAssertTrue(editorTabs(titled: "artist", in: window).firstMatch.waitToExist(timeout: 10), "Option+Return opens a new tab")
        XCTAssertTrue(editorTabs(titled: "album", in: window).firstMatch.exists, "The second open must keep the first tab")
        XCTAssertEqual(app.children(matching: .window).count, 1, "Both open in this window, not a new one")
    }

    // A floating panel reports as a dialog, and an app-rooted search walks every window's tree.
    private func switcherPanel(in app: XCUIApplication) -> XCUIElement {
        app.children(matching: .any).matching(identifier: "quick-switcher-panel").firstMatch
    }

    // A segment carries its selection in its value, 1 or 0; `isSelected` covers tabs on macOS 27.
    private func isSelected(_ segment: XCUIElement) -> Bool {
        segment.isSelected || (segment.value as? NSNumber)?.intValue == 1
    }

    // A result is a row of the system list, read by the name VoiceOver speaks.
    private func result(_ name: String, in panel: XCUIElement) -> XCUIElement {
        panel.descendants(matching: .any).matching(NSPredicate(format: "label == %@", name)).firstMatch
    }
}
