import AppKit
@testable import TablePro
import Testing

@MainActor
struct ExternalConnectionFilterDisclosureTests {
    private func connection() -> DatabaseConnection {
        DatabaseConnection(
            name: "Local", host: "127.0.0.1", port: 5_432,
            database: "shop", username: "postgres", type: .postgresql
        )
    }

    // The accessory holds everything the link's sender wrote: the filter first, then the target.
    private func shownText(in alert: NSAlert) -> String {
        let scroll = alert.accessoryView as? NSScrollView
        return (scroll?.documentView as? NSTextView)?.string ?? ""
    }

    private func shownFilter(in alert: NSAlert) -> String? {
        let text = shownText(in: alert)
        let header = String(localized: "Filter:") + "\n"
        guard text.hasPrefix(header) else { return nil }
        return text.dropFirst(header.count).components(separatedBy: "\n\n").first
    }

    @Test("The whole condition is shown, however long")
    func showsWholeCondition() {
        let condition = "id > 0" + String(repeating: " ", count: 400) + "OR (SELECT pg_sleep(30)) IS NULL"
        let alert = ExternalConnectionAlertPrompt.makeAlert(
            for: connection(), filter: .condition(condition), offerAlwaysAllow: false
        )
        #expect(shownFilter(in: alert) == condition)
    }

    @Test("Invisible characters in the condition are revealed")
    func revealsInvisibleCharacters() throws {
        let alert = ExternalConnectionAlertPrompt.makeAlert(
            for: connection(), filter: .condition("id = 1\u{202E}--"), offerAlwaysAllow: false
        )
        let shown = try #require(shownFilter(in: alert))
        #expect(!shown.contains("\u{202E}"))
        #expect(shown.contains("<RLO>"))
    }

    @Test("A column filter is shown as column, operation and value")
    func showsColumnFilter() {
        let alert = ExternalConnectionAlertPrompt.makeAlert(
            for: connection(),
            filter: .column(name: "status", operation: "=", value: "active"),
            offerAlwaysAllow: false
        )
        #expect(shownFilter(in: alert) == "status = active")
    }

    @Test("The target is still named next to the filter")
    func namesTargetWithFilter() {
        let alert = ExternalConnectionAlertPrompt.makeAlert(
            for: connection(), filter: .condition("id > 0"), offerAlwaysAllow: false
        )
        #expect(shownText(in: alert).contains("127.0.0.1:5432"))
        #expect(shownText(in: alert).contains("shop"))
        #expect(alert.buttons.count == 2)
    }

    @Test("The filter box shows a scroller whenever the filter overflows it")
    func overflowShowsScroller() throws {
        let padded = "id > 0" + String(repeating: "\n", count: 40) + "OR (SELECT pg_sleep(30)) IS NULL"
        let alert = ExternalConnectionAlertPrompt.makeAlert(
            for: connection(), filter: .condition(padded), offerAlwaysAllow: false
        )
        let box = try #require(alert.accessoryView as? NSScrollView)
        #expect(box.scrollerStyle == .legacy)
        #expect(box.autohidesScrollers)
        #expect(shownText(in: alert).hasPrefix(String(localized: "Filter:") + "\n" + padded))
    }

    @Test("A link without a filter shows no filter")
    func noFilterNoFilterSection() {
        let alert = ExternalConnectionAlertPrompt.makeAlert(for: connection(), offerAlwaysAllow: true)
        #expect(shownFilter(in: alert) == nil)
        #expect(shownText(in: alert).contains("127.0.0.1:5432"))
    }

    @Test("A line break in the user name cannot draw a filter the link does not carry")
    func userNameCannotForgeAFilter() {
        var forged = connection()
        forged.username = "alice\n\n" + String(localized: "Filter:") + "\nstatus = 'active'"
        let alert = ExternalConnectionAlertPrompt.makeAlert(for: forged, filter: .condition("id > 0"), offerAlwaysAllow: false)
        let lines = shownText(in: alert).components(separatedBy: "\n")
        #expect(lines.filter { $0 == String(localized: "Filter:") }.count == 1)
        #expect(shownFilter(in: alert) == "id > 0")
    }
}
