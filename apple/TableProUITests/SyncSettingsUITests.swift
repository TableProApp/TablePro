import XCTest

final class SyncSettingsUITests: UITestCase {
    // A fresh sandbox is signed out, so neither provider can be chosen yet: each asks for the plan it needs and the
    // picker stays on Off.
    func testProviderPickerOffersEveryProviderAndAsksForAPlanWhenSignedOut() throws {
        let app = try launchOpeningURL("tablepro://settings/sync")

        let settings = settingsWindow(in: app)
        XCTAssertTrue(settings.waitToExist(timeout: 10), "A settings link must open the settings window")
        XCTAssertTrue(
            waitForPredicate(timeout: 5) { settings.title == "Sync" },
            "The sync link must open the Sync pane, the window is titled \(settings.title)"
        )

        // Off, the providers are tiles with what each does; choosing one signed out asks for a plan and leaves Off.
        let off = settings.descendants(matching: .any)["settings-sync-choice-off"]
        XCTAssertTrue(waitUntilHittable(off, timeout: 5), "The pane must offer the providers as choices")
        XCTAssertTrue(isChosen(off), "A new Mac syncs with nothing")
        attachScreenshot(of: settings, named: "settings-sync-off")

        for (identifier, provider) in [("tablepro-sync", "TablePro Sync"), ("icloud", "iCloud")] {
            let tile = settings.descendants(matching: .any)["settings-sync-choice-\(identifier)"]
            XCTAssertTrue(tile.waitToExist(timeout: 5), "The pane must offer \(provider)")
            tile.click()

            let alert = settings.children(matching: .sheet).firstMatch
            XCTAssertTrue(alert.waitToExist(timeout: 5), "Choosing \(provider) signed out must ask for a plan")
            XCTAssertTrue(alert.buttons["Cancel"].exists, "The plan sheet must let the person back out")
            alert.buttons["Cancel"].click()
            XCTAssertTrue(waitForPredicate(timeout: 5) { !alert.exists }, "Cancel must close the plan sheet")
            XCTAssertTrue(isChosen(off), "Backing out of \(provider) must leave the Mac on Off")
        }
    }

    // Not the base class's isOn: a choice tile can report its pick through isSelected alone.
    private func isChosen(_ toggle: XCUIElement) -> Bool {
        if let number = toggle.value as? NSNumber { return number.boolValue }
        return (toggle.value as? String) == "1" || toggle.isSelected
    }
}
