import XCTest

// The Terminal module's two flows: a connection's own client, and a shell. The module is off by default, so each launch
// turns it on through the argument domain: the recorded default, which is read with bool(forKey:), since the switch's
// own key reads only a Bool and the argument domain holds the string YES.
final class TerminalTabUITests: UITestCase {
    private static let moduleOn = ["-com.TablePro.modules.terminal.default", "YES"]

    private func terminalText(in window: XCUIElement) -> XCUIElement {
        window.descendants(matching: .textView).matching(identifier: "terminal.surface").firstMatch
    }

    private func waitForText(_ needle: String, in terminal: XCUIElement, timeout: TimeInterval = 30) -> Bool {
        UITestPoll.until(timeout: timeout) {
            (terminal.value as? String)?.contains(needle) == true
        }
    }

    func testOpenInSqlite3ListsTheFixtureTablesAndCloseTabEndsIt() throws {
        let launch = try launchWithFixture(arguments: Self.moduleOn)
        menuItem("Open in sqlite3", under: "Database", in: launch.app).click()

        let terminal = terminalText(in: launch.window)
        XCTAssertTrue(terminal.waitToExist(timeout: 30), "Open in sqlite3 must open a terminal tab")
        XCTAssertTrue(waitForText("SQLite version", in: terminal), "sqlite3 must print its banner")
        terminal.typeText(".tables\r")
        XCTAssertTrue(waitForText("artist", in: terminal), "sqlite3 must list the fixture's tables")
        XCTAssertTrue(waitForText("track", in: terminal), "sqlite3 must list every fixture table")

        launch.app.typeShortcut(.closeTab)
        // The PATH picks the sqlite3. One with no line editor, such as the Android SDK's on the CI runner, looks the same
        // at its prompt as at work, so the app asks first. TerminalProgramActivityTests holds macOS's own to no question.
        let closeAnyway = launch.window.sheets.buttons["Close Anyway"]
        XCTAssertTrue(
            UITestPoll.until(timeout: 15) { !terminal.exists || closeAnyway.exists },
            "Close Tab must close the terminal tab or ask first"
        )
        if closeAnyway.exists {
            closeAnyway.click()
        }
        XCTAssertTrue(
            UITestPoll.until(timeout: 15) { !terminal.exists },
            "Close Tab must take the terminal tab with it"
        )
    }

    func testNewTerminalTabOpensAShellThatRunsWhatIsTyped() throws {
        let launch = try launchWithFixture(arguments: Self.moduleOn)
        launch.app.typeShortcut(.newTerminalTab)

        let terminal = terminalText(in: launch.window)
        XCTAssertTrue(terminal.waitToExist(timeout: 30), "New Terminal Tab must open a terminal tab")
        XCTAssertTrue(UITestPoll.until(timeout: 30) { self.holdsKeyboardFocus(terminal) }, "The shell must take the keys")
        terminal.typeText("echo tp-marker-$((6*7))\r")
        XCTAssertTrue(waitForText("tp-marker-42", in: terminal), "The shell must run the echo")
    }
}
