//
//  ForeignKeyLookupServiceTests.swift
//  TableProTests
//

import Foundation
import SQLite3
@testable import TablePro
import TableProPluginKit
import Testing

// The statements run on a real SQLite, since a page that ends before a row is what went wrong.
struct ForeignKeyLookupServiceTests {
    private struct Refused: Error {}

    private struct Table {
        let name: String
        let key: ForeignKeyLookupColumn
        let setup: String
    }

    private static let label = ForeignKeyLookupColumn(name: "name", type: .text(rawType: "TEXT"))

    private static let count = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60)"

    private static let numbers = Table(
        name: "numbers",
        key: ForeignKeyLookupColumn(name: "id", type: .integer(rawType: "INTEGER")),
        setup: """
            CREATE TABLE numbers (id INTEGER PRIMARY KEY, name TEXT);
            \(count) INSERT INTO numbers SELECT i, 'tel 900, 901' FROM n;
            INSERT INTO numbers VALUES (900, 'Grace');
            """
    )

    private static let codes = Table(
        name: "codes",
        key: ForeignKeyLookupColumn(name: "code", type: .text(rawType: "TEXT")),
        setup: """
            CREATE TABLE codes (code TEXT PRIMARY KEY, name TEXT);
            \(count) INSERT INTO codes SELECT 'A' || i, 'Russia, USSR' FROM n;
            INSERT INTO codes VALUES ('US', 'United States');
            """
    )

    private static let days = Table(
        name: "days",
        key: ForeignKeyLookupColumn(name: "day", type: .date(rawType: "DATE")),
        setup: """
            CREATE TABLE days (day DATE PRIMARY KEY, name TEXT);
            INSERT INTO days VALUES ('2024-01-01', 'after 2024-01-31'), ('2024-01-31', 'Ada');
            """
    )

    private func look(
        up term: String,
        in table: Table,
        refusingTheKeyRead: Bool = false
    ) async throws -> (rows: [ForeignKeyLookupService.Row], keyWasChecked: Bool, reads: Int) {
        var handle: OpaquePointer?
        defer { sqlite3_close(handle) }
        try #require(sqlite3_open(":memory:", &handle) == SQLITE_OK)
        let database = try #require(handle)
        try #require(sqlite3_exec(database, table.setup, nil, nil, nil) == SQLITE_OK)

        let dialect = SQLDialectDescriptor(
            identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
            likeEscapeStyle: .explicit, paginationStyle: .limit, caseSensitivityStyle: .collationDefined
        )
        var reads = 0
        let outcome = try await ForeignKeyLookupService.outcome(
            key: table.key, labels: [Self.label], term: term, databaseType: .sqlite
        ) { match in
            ForeignKeyLookupQuery.rows(
                quotedTable: "\"\(table.name)\"", key: table.key, labels: [Self.label], searchTerm: term,
                matching: match, dialect: dialect, stringLiteralPrefix: "", databaseType: .sqlite,
                quoteIdentifier: { "\"\($0)\"" }
            )
        } read: { query in
            reads += 1
            if refusingTheKeyRead, reads == 2 { throw Refused() }
            return try Self.read(query, from: database)
        }
        guard case .rows(let rows, let checked) = outcome else {
            Issue.record("the term was not searched")
            throw Refused()
        }
        return (rows, checked, reads)
    }

    private static func read(_ query: String, from database: OpaquePointer) throws -> QueryResult {
        var statement: OpaquePointer?
        defer { sqlite3_finalize(statement) }
        guard sqlite3_prepare_v2(database, query, -1, &statement, nil) == SQLITE_OK else { throw Refused() }
        var rows: [[PluginCellValue]] = []
        while sqlite3_step(statement) == SQLITE_ROW {
            rows.append((0 ..< sqlite3_column_count(statement)).map { column in
                sqlite3_column_text(statement, column).map { .text(String(cString: $0)) } ?? .null
            })
        }
        return QueryResult(columns: [], columnTypes: [], rows: rows, rowsAffected: 0, executionTime: 0, error: nil)
    }

    private func keyReturnWrites(
        for term: String, in table: Table, refusingTheKeyRead: Bool = false
    ) async throws -> String? {
        let found = try await look(up: term, in: table, refusingTheKeyRead: refusingTheKeyRead)
        let entries = ForeignKeyPickerEntry.build(rows: found.rows, term: term, keyType: table.key.type)
        let selected = ForeignKeyPickerEntry.defaultSelection(
            in: entries, term: term, currentValue: nil, keyWasChecked: found.keyWasChecked
        )
        return entries.first { $0.id == selected }?.committedValue
    }

    @Test("Return writes the typed number key past a full page of labels that hold it")
    func numberKeyPastThePage() async throws {
        #expect(try await keyReturnWrites(for: "900", in: Self.numbers) == "900")

        let found = try await look(up: "900", in: Self.numbers)
        #expect(found.rows.prefix(2).map(\.key) == ["900", "1"])
        #expect(found.rows.map(\.id) == Array(0 ..< 50))
    }

    @Test("Return writes the typed text key past a full page of labels that hold it")
    func textKeyPastThePage() async throws {
        #expect(try await keyReturnWrites(for: "US", in: Self.codes) == "US")
        #expect(try await look(up: "US", in: Self.codes).rows.first?.labels == ["United States"])
    }

    @Test("A number spelled another way names the same key")
    func numberInAnotherSpelling() async throws {
        #expect(try await keyReturnWrites(for: "0900", in: Self.numbers) == "900")
    }

    @Test("Return takes the first row found when no row has the typed key")
    func missingKeyTakesTheFirstRow() async throws {
        #expect(try await keyReturnWrites(for: "901", in: Self.numbers) == "1")
        #expect(try await keyReturnWrites(for: "USSR", in: Self.codes) == "A1")
    }

    @Test("Return writes the term when the typed key could not be looked up")
    func keyReadThatFailsKeepsTheTerm() async throws {
        #expect(try await keyReturnWrites(for: "900", in: Self.numbers, refusingTheKeyRead: true) == "900")
        #expect(try await keyReturnWrites(for: "US", in: Self.codes, refusingTheKeyRead: true) == "US")
        #expect(try await keyReturnWrites(for: "2024-01-31", in: Self.days) == "2024-01-31")
    }

    @Test("A key the page shows, or a word no number key can hold, costs no second read")
    func keyOnThePageIsReadOnce() async throws {
        let shown = try await look(up: "42", in: Self.numbers)
        #expect(shown.rows.map(\.key) == ["42"])
        #expect(shown.keyWasChecked && shown.reads == 1)
        #expect(try await look(up: "tel", in: Self.numbers).reads == 1)
        #expect(try await keyReturnWrites(for: "tel", in: Self.numbers) == "1")
    }
}
