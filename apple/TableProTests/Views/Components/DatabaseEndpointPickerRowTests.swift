//
//  DatabaseEndpointPickerRowTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct DatabaseEndpointPickerRowTests {
    private func connection(_ name: String, safeMode: SafeModeLevel = .silent) -> DatabaseConnection {
        var connection = DatabaseConnection(name: name, type: .postgresql)
        connection.safeModeLevel = safeMode
        return connection
    }

    private func names(_ rows: [DatabaseEndpointPickerRow]) -> [String] { rows.map(\.title) }

    @Test("Return takes the first row that matches the search")
    func returnTakesTheFirstMatch() {
        let rows = DatabaseEndpointPickerRow.connections([connection("Orders"), connection("Music")], side: .source)
        let matching = DatabaseEndpointPickerRow.matching(rows, query: " mus ")
        #expect(names(matching) == ["Music"])
        #expect(DatabaseEndpointPickerRow.highlight(nil, in: matching, current: nil) == matching.first?.id)
    }

    @Test("The arrows step over a connection that can't be a target, and stop at the ends")
    func arrowsSkipWhatCannotBeChosen() {
        let rows = DatabaseEndpointPickerRow.connections(
            [connection("A"), connection("Locked", safeMode: .readOnly), connection("B")],
            side: .target
        )
        #expect(rows.map(\.isEnabled) == [true, false, true])
        let first = DatabaseEndpointPickerRow.highlight(nil, in: rows, current: nil)
        #expect(first == rows[0].id)
        let second = DatabaseEndpointPickerRow.moved(from: first, by: 1, in: rows)
        #expect(second == rows[2].id)
        #expect(DatabaseEndpointPickerRow.moved(from: second, by: 1, in: rows) == rows[2].id)
        #expect(DatabaseEndpointPickerRow.moved(from: first, by: -1, in: rows) == rows[0].id)
    }

    @Test("A read-only connection can still be read from")
    func readOnlyIsASource() {
        let rows = DatabaseEndpointPickerRow.connections([connection("Locked", safeMode: .readOnly)], side: .source)
        #expect(rows.first?.isEnabled == true)
    }

    @Test("Nothing is highlighted when nothing can be chosen")
    func nothingToHighlight() {
        let rows = DatabaseEndpointPickerRow.connections([connection("Locked", safeMode: .readOnly)], side: .target)
        #expect(DatabaseEndpointPickerRow.highlight(nil, in: rows, current: nil) == nil)
        #expect(DatabaseEndpointPickerRow.moved(from: nil, by: 1, in: rows) == nil)
        #expect(DatabaseEndpointPickerRow.moved(from: nil, by: 1, in: []) == nil)
    }

    @Test("Opening the chooser again starts on what was chosen, at every level")
    func startsOnTheCurrentChoice() {
        let shop = connection("Shop")
        let current = DatabaseEndpoint.from(connection: shop).withDatabase("orders").withSchema("audit")

        let connections = DatabaseEndpointPickerRow.connections([connection("Music"), shop], side: .source)
        #expect(DatabaseEndpointPickerRow.highlight(nil, in: connections, current: current) == connections[1].id)

        let databases = DatabaseEndpointPickerRow.databases(["app", "orders"], of: shop, opensSchemas: true)
        #expect(DatabaseEndpointPickerRow.highlight(nil, in: databases, current: current) == databases[1].id)

        let schemas = DatabaseEndpointPickerRow.schemas(["public", "audit"], of: current)
        #expect(DatabaseEndpointPickerRow.highlight(nil, in: schemas, current: current) == schemas[1].id)
        #expect(schemas.map { $0.isPick(of: current) } == [false, true])
    }

    @Test("Going back lands on the row that opened the level")
    func backLandsOnTheRowThatOpened() {
        let shop = connection("Shop")
        let connections = DatabaseEndpointPickerRow.connections([connection("Music"), shop], side: .source)
        #expect(DatabaseEndpointRoute.databases(shop.id).rowID == connections[1].id)

        let databases = DatabaseEndpointPickerRow.databases(["app", "orders"], of: shop, opensSchemas: true)
        guard case .open(let route) = databases[1].choice else {
            Issue.record("a database with schemas should open them")
            return
        }
        #expect(route.rowID == databases[1].id)
    }

    @Test("A connection that lists no databases has itself to choose")
    func noDatabasesLeavesTheConnection() {
        let rows = DatabaseEndpointPickerRow.databases([], of: connection("Shop"), opensSchemas: true)
        #expect(rows.count == 1)
        guard case .pick = rows.first?.choice else {
            Issue.record("the only row should pick the connection's own database")
            return
        }
    }
}
