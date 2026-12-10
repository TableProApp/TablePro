import XCTest

final class TourSignInUITests: UITestCase {
    private static let guideEnvironment = ["TABLEPRO_UI_TEST_SHOW_SETUP_GUIDE": "1"]

    func testTheSignInPageOpensTheSignInSheetOverTheTourAndCancelKeepsThePage() throws {
        let app = try launchApp(environment: Self.guideEnvironment)
        let guide = window("setup-guide", in: app)
        XCTAssertTrue(guide.waitToExist(timeout: 15), "An empty library at first launch must open the setup guide")

        let newConnection = guide.descendants(matching: .any)["setup-guide-origin-new-connection"]
        XCTAssertTrue(waitUntilHittable(newConnection, timeout: 5))
        newConnection.click()
        let primary = guide.descendants(matching: .button)["setup-guide-primary"]
        let signInPage = guide.descendants(matching: .any)["setup-guide-step-sign-in"]
        for _ in 0 ..< 3 where !signInPage.exists {
            XCTAssertTrue(waitUntilHittable(primary, timeout: 5))
            primary.click()
            _ = signInPage.waitToExist(timeout: 2)
        }
        XCTAssertTrue(signInPage.exists, "A signed-out Mac reaches the Sign In page")

        guide.descendants(matching: .button)["setup-guide-sign-in"].click()
        let sheet = guide.children(matching: .sheet).firstMatch
        XCTAssertTrue(sheet.waitToExist(timeout: 5), "Sign In… opens the sign-in sheet over the tour")
        XCTAssertTrue(sheet.descendants(matching: .button)["sign-in-sign-in"].waitToExist(timeout: 5))
        XCTAssertEqual(
            app.children(matching: .window).matching(identifier: "sign-in").count, 0,
            "No sign-in window opens beside the tour"
        )

        sheet.descendants(matching: .button)["sign-in-cancel"].click()
        XCTAssertTrue(waitForPredicate(timeout: 5) { !sheet.exists }, "Cancel closes the sheet")
        XCTAssertTrue(signInPage.exists, "The tour stays on its Sign In page")
    }
}
