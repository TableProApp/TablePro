import XCTest

final class QueryHistoryPanelUITests: UITestCase {
    private static let queries = [
        ("SELECT name FROM genre;", "Rock"),
        ("SELECT title FROM album;", "North"),
        ("SELECT name FROM artist;", "Ada"),
    ]

    // Sending a query back to the editor is what the History navigator is for, and every route to it once shipped dead.
    func testTheHistoryNavigatorLoadsAnEntryIntoTheEditor() throws {
        let launch = try launchWithFixture()
        let app = launch.app
        let window = launch.window

        let grid = dataGrid(in: window)
        for (sql, firstValue) in Self.queries {
            typeQuery(sql, in: window)
            app.typeShortcut(.runQuery)
            XCTAssertTrue(gridCell(showing: firstValue, in: grid).waitToExist(timeout: 15), "\(sql) must run")
        }

        app.typeShortcut(.newTab)
        let editor = queryEditor(in: window)
        XCTAssertTrue(waitForEditorText(editor) { $0.isEmpty }, "Cmd+T must open an empty query tab")
        let tabCount = editorTabs(in: window).count

        app.typeShortcut(.toggleHistory)
        let list = window.tables.matching(identifier: "query-history-list").firstMatch
        XCTAssertTrue(list.waitToExist(timeout: 10), "Cmd+Y must show the History navigator")
        // Row 0 is the day's section header.
        XCTAssertTrue(list.tableRows.element(boundBy: 3).waitToExist(timeout: 10), "The navigator must list all three runs")

        XCTAssertTrue(
            window.searchFields.matching(identifier: "query-history-search-field").firstMatch.exists,
            "The navigator must own a search field"
        )
        XCTAssertTrue(
            window.descendants(matching: .any).matching(identifier: "query-history-filter-menu").firstMatch.exists,
            "The navigator must offer its filters"
        )

        let newest = list.tableRows.element(boundBy: 1)
        XCTAssertTrue(waitUntilHittable(newest, timeout: 10), "The navigator must finish opening")
        // A row AppKit reports as disabled selects through accessibility without a mouse-down, so the
        // list never takes the keyboard. A coordinate click is a real mouse-down.
        clickAtCenter(newest)
        XCTAssertTrue(waitForPredicate(timeout: 5) { newest.isSelected }, "Clicking a row must select it")
        let preview = window.textViews.matching(identifier: "query-history-detail-query").firstMatch
        if !preview.waitToExist(timeout: 3) {
            app.typeShortcut(.toggleInspector)
            clickAtCenter(newest)
        }
        XCTAssertTrue(
            waitForEditorText(preview) { $0.contains("FROM artist") },
            "The inspector must show the newest run, got '\(editorText(preview))'"
        )

        app.typeKey(.downArrow, modifierFlags: [])
        XCTAssertTrue(
            waitForEditorText(preview) { $0.contains("FROM album") },
            "Down arrow after a click must move to the next entry, got '\(editorText(preview))'"
        )
        XCTAssertEqual(editorText(editor), "", "Arrowing through history must not type into the editor")

        app.typeKey(.return, modifierFlags: [])
        XCTAssertTrue(
            waitForEditorText(editor) { $0.contains("FROM album") },
            "Return must open the selected entry in the editor, got '\(editorText(editor))'"
        )
        XCTAssertEqual(editorTabs(in: window).count, tabCount, "An empty query tab in front takes the query instead of a second tab")

        app.typeShortcut(.toggleHistory)
        XCTAssertTrue(list.waitToExist(timeout: 5), "Cmd+Y reveals the navigator and never hides it")
    }

    // The inspector's copy of the query is a text view too.
    private func queryEditor(in window: XCUIElement) -> XCUIElement {
        window.textViews.matching(NSPredicate(format: "identifier != %@", "query-history-detail-query")).firstMatch
    }
}
