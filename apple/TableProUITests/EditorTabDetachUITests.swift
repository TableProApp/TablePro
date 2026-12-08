import XCTest

// Once one connection is hosted by two windows, the tab must not be lost from both, and the shared
// session must not go down with whichever window closes first.
final class EditorTabDetachUITests: UITestCase {
    func testDraggingATabOutOfTheStripOpensItInItsOwnWindow() throws {
        let tables = ["album", "artist", "genre"]
        let launch = try launchWithFixture([ConnectionSeed(tabs: tables.map { SeededTab.table($0) })])
        let app = launch.app
        let window = launch.window

        XCTAssertTrue(
            waitForPredicate(timeout: 20) { self.editorTabTitles(in: window) == tables },
            "The strip must restore a tab per table, got \(editorTabTitles(in: window))"
        )
        let dragged = editorTabs(titled: "genre", in: window).firstMatch
        XCTAssertTrue(waitUntilHittable(dragged, timeout: 20), "The dragged tab must be hittable")

        // Fast enough to land while the table the press opened is still loading.
        dragged.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).click(
            forDuration: 0.02,
            thenDragTo: window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6)),
            withVelocity: XCUIGestureVelocity(rawValue: 6_000),
            thenHoldForDuration: 0
        )

        let windows = app.children(matching: .window)
        XCTAssertTrue(waitForPredicate(timeout: 20) { windows.count == 2 }, "The drop must open a second window")
        let detached = windows.matching(NSPredicate(format: "title CONTAINS %@", "genre")).firstMatch
        XCTAssertTrue(detached.waitToExist(timeout: 20), "A window must be titled for the dragged tab")
        XCTAssertTrue(
            gridCell(showing: "Rock", in: dataGrid(in: detached)).waitToExist(timeout: 20),
            "The new window must load the table the drop interrupted"
        )
    }

    func testADetachedTabWorksInItsOwnWindowAndTheOriginalKeepsWorking() throws {
        let tables = ["album", "artist", "genre"]
        let launch = try launchWithFixture([ConnectionSeed(tabs: tables.map { SeededTab.table($0) })])
        let app = launch.app
        let window = launch.window

        XCTAssertTrue(
            waitForPredicate(timeout: 20) { self.editorTabTitles(in: window) == tables },
            "The strip must restore a tab per table, got \(editorTabTitles(in: window))"
        )
        let moved = editorTabs(titled: "genre", in: window).firstMatch
        XCTAssertTrue(waitUntilHittable(moved, timeout: 20), "The tab to move must be on screen")
        moved.rightClick()
        let command = contextMenuItem("Move Tab to New Window", in: app)
        XCTAssertTrue(command.waitToExist(timeout: 5), "The tab's menu must offer Move Tab to New Window")
        command.click()

        // `mainWindow(in:)` re-resolves to either window once there are two, so each is found by what it holds.
        let windows = app.children(matching: .window)
        XCTAssertTrue(waitForPredicate(timeout: 20) { windows.count == 2 }, "The move must open a second window")
        let detached = windows.matching(NSPredicate(format: "title CONTAINS %@", "genre")).firstMatch
        XCTAssertTrue(detached.waitToExist(timeout: 20), "A window must be titled for the moved tab")
        XCTAssertTrue(
            gridCell(showing: "Rock", in: dataGrid(in: detached)).waitToExist(timeout: 20),
            "The new window must show the moved table"
        )
        XCTAssertTrue(
            editorTabTitles(in: detached).isEmpty,
            "A window holding one tab hides its strip, got \(editorTabTitles(in: detached))"
        )
        XCTAssertTrue(
            waitForPredicate(timeout: 20) {
                windows.allElementsBoundByIndex.contains { self.editorTabTitles(in: $0) == ["album", "artist"] }
            },
            "The original window must keep the tabs that stayed behind"
        )

        detached.buttons[XCUIIdentifierCloseWindow].click()
        XCTAssertTrue(
            waitForPredicate(timeout: 20) { windows.count == 1 },
            "Closing the detached window must close it rather than empty it"
        )

        let original = mainWindow(in: app)
        XCTAssertEqual(editorTabTitles(in: original), ["album", "artist"], "The remaining window keeps its tabs")
        selectEditorTab(titled: "artist", in: original)
        XCTAssertTrue(
            gridCell(showing: "Ada", in: dataGrid(in: original)).waitToExist(timeout: 20),
            "The connection must still load a table after the other window closed"
        )
    }
}
