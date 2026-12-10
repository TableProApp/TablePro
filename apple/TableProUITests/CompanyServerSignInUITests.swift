import XCTest

final class CompanyServerSignInUITests: UITestCase {
    func testUseACompanyServerOpensTheSignInSheetOverAccountAndTakesOneAddress() throws {
        let app = try launchOpeningURL("tablepro://settings/account")
        let settings = settingsWindow(in: app)
        XCTAssertTrue(settings.waitToExist(timeout: 10), "A settings link must open the settings window")
        XCTAssertTrue(waitForPredicate(timeout: 5) { settings.title == "Account" })

        let useCompanyServer = settings.descendants(matching: .button)["account-use-company-server"]
        XCTAssertTrue(scrollUntilHittable(useCompanyServer, in: settings, timeout: 10), "Signed out, Account offers a company server")
        useCompanyServer.click()

        let sheet = settings.children(matching: .sheet).firstMatch
        XCTAssertTrue(sheet.waitToExist(timeout: 5), "Use a Company Server… opens the sign-in sheet over Account")
        let address = sheet.descendants(matching: .textField)["sign-in-company-server-address"]
        XCTAssertTrue(address.waitToExist(timeout: 5), "The sheet starts at the address")
        XCTAssertFalse(sheet.descendants(matching: .button)["sign-in-company-server-back"].exists, "Nothing to go back to")
        let continueButton = sheet.descendants(matching: .button)["sign-in-company-server-continue"]
        XCTAssertFalse(continueButton.isEnabled, "Continue waits for an address")

        XCTAssertTrue(waitUntilHittable(address, timeout: 5))
        address.click()
        address.typeText("http://tablepro.example.com")
        XCTAssertTrue(
            sheet.descendants(matching: .any)["sign-in-error"].waitToExist(timeout: 5),
            "Plain http to another machine is no company server, and the sheet says so"
        )
        XCTAssertFalse(continueButton.isEnabled)

        address.typeKey("a", modifierFlags: .command)
        address.typeText("tablepro.example.com")
        XCTAssertTrue(waitForPredicate(timeout: 5) { continueButton.isEnabled }, "A host alone is the server's https address")

        sheet.descendants(matching: .button)["sign-in-cancel"].click()
        XCTAssertTrue(waitForPredicate(timeout: 5) { !sheet.exists }, "Cancel closes the sheet")
        XCTAssertEqual(settings.title, "Account")
    }
}
