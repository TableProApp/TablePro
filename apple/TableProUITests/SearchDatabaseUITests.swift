import XCTest

// #3601: Search Database finds which table holds a value and opens that table filtered to its rows.
final class SearchDatabaseUITests: UITestCase {
    func testSearchFindsTheTableHoldingAValueAndOpensItFiltered() throws {
        let launch = try launchWithFixture()
        let window = launch.window
        let app = launch.app

        menuItem("Search Database…", under: "Database", in: app).click()

        let term = window.searchFields.matching(identifier: "database-search-term").firstMatch
        XCTAssertTrue(waitUntilHittable(term, timeout: 20), "Search Database must show the Search navigator's field")
        let scope = window.descendants(matching: .any).matching(identifier: "database-search-scope").firstMatch
        XCTAssertTrue(
            waitForPredicate(timeout: 30) { scope.exists && scope.isEnabled },
            "The navigator must read the tables it can search"
        )
        term.click()
        app.typeText("brook\r")

        let summary = window.staticTexts.matching(identifier: "database-search-summary").firstMatch
        XCTAssertTrue(summary.waitToExist(timeout: 60), "The search must finish and say what it found")
        XCTAssertTrue(
            (summary.value as? String ?? summary.label).contains("1 table holds"),
            "Only artist holds Brook"
        )

        let results = window.tables.matching(identifier: "database-search-results").firstMatch
        let match = results.tableRows.element(boundBy: 0)
        XCTAssertTrue(waitUntilHittable(match, timeout: 20), "The match must be listed")
        doubleClickAtCenter(match)

        XCTAssertTrue(
            waitForPredicate(timeout: 30) { self.editorTabs(titled: "artist", in: window).firstMatch.exists },
            "Opening a match must open its table in a tab"
        )
        XCTAssertTrue(results.exists, "The results stay in the navigator after a match opens")
        let grid = fixtureGrid(in: window, app: app)
        XCTAssertTrue(grid.waitForValue("Brook", row: 1, column: 2, timeout: 30), "The tab must show the matching row")
        XCTAssertFalse(
            grid.cell(row: 2, column: 2).waitToExist(timeout: 2),
            "The tab must be filtered to the matching rows"
        )
    }
}
