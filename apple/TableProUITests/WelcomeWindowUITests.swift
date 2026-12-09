import XCTest

final class WelcomeWindowUITests: UITestCase {
    func testALaunchOpensOneWelcomeWindowAsAnOrdinaryApp() throws {
        let app = try launchApp()
        let welcome = welcomeWindow(in: app)
        XCTAssertTrue(welcome.waitToExist(timeout: 10))

        XCTAssertTrue(
            welcome.buttons["welcome-open-sample"].waitToExist(timeout: 10),
            "The welcome window must offer the sample database beside the list"
        )
        XCTAssertTrue(
            welcome.staticTexts["Connect to a Database"].waitToExist(timeout: 10),
            "An empty store must say how to start where the list would be"
        )
        XCTAssertFalse(window("setup-guide", in: app).exists, "The UI test sandbox opens no setup guide unless asked")
        XCTAssertEqual(
            app.children(matching: .window).count,
            1,
            "Launch must open the welcome window alone, not one window per restored connection"
        )
        XCTAssertFalse(window("support", in: app).exists, "Launching must never present the support screen")
        XCTAssertTrue(waitForActivationPolicy(.regular), "A launch the person asked for is an ordinary app")
    }

    // The one flow left on the bundled Chinook sample: opening it is what is under test.
    func testOpenSampleDatabaseOpensTheSample() throws {
        let app = try launchApp()
        let welcome = welcomeWindow(in: app)
        let open = welcome.buttons["welcome-open-sample"]
        XCTAssertTrue(open.waitToExist(timeout: 10))
        XCTAssertTrue(waitUntilHittable(open, timeout: 5))
        open.click()

        let window = mainWindow(in: app)
        XCTAssertTrue(waitForObjectBrowser(in: window), "Open Sample Database must open a connected window")
        XCTAssertTrue(objectBrowserRow("Track", in: window).waitToExist(timeout: 10), "The sidebar must list Chinook's tables")
        XCTAssertTrue(waitForClickableRows(in: dataGrid(in: window)), "The sample must open Track with its rows")
        // The accessibility title joins the subtitle, which names the connection.
        XCTAssertTrue(
            waitForPredicate(timeout: 10) { window.title.hasPrefix("Track – Music Store (Sample)") },
            "The window must name the open table, then the sample connection, it reads '\(window.title)'"
        )
        XCTAssertFalse(welcome.exists, "Opening the sample takes the place of the welcome window")
    }

    func testTheVersionShowsAndSoftwareUpdateReadsOnlyTheSandbox() throws {
        let app = try launchApp()
        let welcome = welcomeWindow(in: app)
        XCTAssertTrue(welcome.waitToExist(timeout: 10))

        let versionLine = welcome.descendants(matching: .any).matching(identifier: "welcome-version-line").firstMatch
        XCTAssertTrue(versionLine.waitToExist(timeout: 10), "The welcome window must show the version")
        let versionText = (versionLine.value as? String).flatMap { $0.isEmpty ? nil : $0 } ?? versionLine.label
        XCTAssertNotNil(
            versionText.range(of: #"^Version \S+ \(\d+\)$"#, options: .regularExpression),
            "The version line must end with the build number, it reads '\(versionText)'"
        )
        let updateIndicator = welcome.descendants(matching: .any).matching(identifier: "update-indicator-button").firstMatch
        XCTAssertFalse(updateIndicator.exists, "A pending update lives in the app menu, never in the titlebar")

        let settings = openSettings(in: app)
        selectSettingsPane("general", page: "software-update", in: settings)

        let action = settings.descendants(matching: .any).matching(identifier: "software-update-action").firstMatch
        XCTAssertTrue(action.waitToExist(timeout: 10), "The Software Update page must show its status row")
        XCTAssertEqual(action.label, "Check Now")

        let headline = settings.descendants(matching: .any).matching(identifier: "software-update-headline").firstMatch
        let headlineText = (headline.value as? String).flatMap { $0.isEmpty ? nil : $0 } ?? headline.label
        XCTAssertTrue(headlineText.hasPrefix("TablePro "), "The row names the running version, it reads '\(headlineText)'")

        // The owner's own last check once leaked in from the real defaults.
        let detail = settings.descendants(matching: .any).matching(identifier: "software-update-detail").firstMatch
        let detailText = (detail.value as? String).flatMap { $0.isEmpty ? nil : $0 } ?? detail.label
        XCTAssertEqual(detailText, "Last checked: never", "A sandboxed run reads only its own update preferences")

        let retiredToggle = settings.descendants(matching: .any).matching(identifier: "welcome-version-info-toggle").firstMatch
        XCTAssertFalse(retiredToggle.exists, "The Welcome version switch is gone")
    }
}
