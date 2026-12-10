import XCTest

final class QueryErrorBannerUITests: UITestCase {
    // A release shipped where a failed query wrote nothing, so nothing ever showed (#2120). With nothing loaded the
    // failure is the results pane's failed state, and the next run that works replaces it.
    func testAFailedQueryShowsTheDatabaseErrorUntilTheNextRun() throws {
        let launch = try launchWithFixture()
        let window = launch.window

        typeQuery("SELECT * FROM nope;", in: window)
        launch.app.typeShortcut(.runQuery)

        let failure = window.staticTexts["query-error-message"].firstMatch
        XCTAssertTrue(failure.waitToExist(timeout: 20), "A rejected query must show its error, not an empty result area")
        let message = (failure.value as? String) ?? failure.label
        XCTAssertTrue(
            message.localizedCaseInsensitiveContains("no such table"),
            "The failed state must carry the database's own message, got '\(message)'"
        )
        XCTAssertTrue(window.buttons["query-error-show-details"].firstMatch.exists, "The failure must offer its details")

        typeQuery("SELECT 1;", in: window)
        launch.app.typeShortcut(.runQuery)
        XCTAssertTrue(failure.waitForNonExistence(timeout: 20), "A query that runs must replace the failed state")
    }
}
