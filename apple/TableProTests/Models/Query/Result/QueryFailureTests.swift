//
//  QueryFailureTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProUIModels
import Testing

struct QueryFailureTests {
    // libpq's own text, as the PostgreSQL driver hands it on, with the SQLSTATE PluginKit adds on its own line.
    private static let postgresMessage = """
        ERROR:  column "total" does not exist
        LINE 5: HAVING total > 100;
                       ^
        (SQLSTATE: 42703)
        """

    @Test("A PostgreSQL error keeps its first line and moves the caret block to the details")
    func postgresSplit() throws {
        let failure = QueryFailure(message: Self.postgresMessage)
        #expect(failure.primary == "column \"total\" does not exist")
        #expect(failure.sqlState == "42703")
        #expect(failure.kind == .unknownName)
        let details = try #require(failure.details)
        #expect(details.contains("LINE 5: HAVING total > 100;"))
        #expect(details.contains("               ^"))
        #expect(details.hasSuffix("SQLSTATE: 42703"))
        #expect(!failure.primary.contains("SQLSTATE"))
    }

    @Test("The caret keeps its column, so it still points under the word in a fixed-width font")
    func caretKeepsItsColumn() throws {
        let details = try #require(QueryFailure(message: Self.postgresMessage).details)
        let lines = details.components(separatedBy: "\n")
        let statement = try #require(lines.first { $0.hasPrefix("LINE 5:") })
        let caret = try #require(lines.first { $0.trimmingCharacters(in: .whitespaces) == "^" })
        let column = try #require(caret.firstIndex(of: "^")).utf16Offset(in: caret)
        let word = try #require(statement.range(of: "total")).lowerBound.utf16Offset(in: statement)
        #expect(column == word)
    }

    @Test("SQLSTATE classes name the failure")
    func sqlStateKinds() {
        #expect(QueryFailure(message: "syntax error at or near \"FORM\" (SQLSTATE: 42601)").kind == .syntax)
        #expect(QueryFailure(message: "duplicate key value (SQLSTATE: 23505)").kind == .constraint)
        #expect(QueryFailure(message: "permission denied for table orders (SQLSTATE: 42501)").kind == .permission)
        #expect(QueryFailure(message: "terminating connection due to administrator command (SQLSTATE: 57P01)").kind == .connectionLost)
    }

    @Test("Without a SQLSTATE the server's words name the failure")
    func textKinds() {
        #expect(QueryFailure(message: "no such table: prodcts").kind == .unknownName)
        #expect(QueryFailure(message: "near \"FORM\": syntax error").kind == .syntax)
        #expect(QueryFailure(message: "UNIQUE constraint failed: users.email").kind == .constraint)
        #expect(QueryFailure(message: "Not connected to database").kind == .connectionLost)
        #expect(QueryFailure(message: "out of memory").kind == .other)
    }

    @Test("Fix with AI is offered only for the statement's own text")
    func statementErrorsOnly() {
        #expect(QueryFailure(message: "no such table: prodcts").isStatementError)
        #expect(QueryFailure(message: "near \"FORM\": syntax error").isStatementError)
        #expect(!QueryFailure(message: "Not connected to database").isStatementError)
        #expect(!QueryFailure(message: "UNIQUE constraint failed: users.email").isStatementError)
        #expect(!QueryFailure(message: "permission denied for table orders (SQLSTATE: 42501)").isStatementError)
        let grouping = QueryFailure(
            message: "ERROR:  column \"orders.customer_id\" must appear in the GROUP BY clause (SQLSTATE: 42803)"
        )
        #expect(grouping.kind == .other)
        #expect(grouping.isStatementError)
        #expect(!QueryFailure(message: "division by zero (SQLSTATE: 22012)").isStatementError)
    }

    @Test("Show Details carries the whole diagnostic, so Copy Details copies the first line too")
    func detailsCarryTheWholeDiagnostic() throws {
        let failure = QueryFailure(message: "ERROR:  column \"total\" does not exist\nLINE 5: HAVING total > 100\n               ^ (SQLSTATE: 42703)")
        let details = try #require(failure.presentation.details)
        #expect(details.hasPrefix(failure.primary))
        #expect(details.contains("LINE 5"))
        #expect(details.contains("SQLSTATE: 42703"))
        // A one-line error says it all in the pane, where the text is selectable, so there is nothing more to show.
        #expect(QueryFailure(message: "no such table: prodcts").presentation.details == nil)
    }

    @Test("A driver's error code moves to the details")
    func errorCodeToDetails() throws {
        let failure = QueryFailure(message: "[1146] Table 'shop.prodcts' doesn't exist (SQLSTATE: 42S02)")
        #expect(failure.primary == "Table 'shop.prodcts' doesn't exist")
        #expect(failure.kind == .unknownName)
        let details = try #require(failure.details)
        #expect(details.contains("1146"))
        #expect(details.contains("SQLSTATE: 42S02"))
    }

    @Test("A one-line message has no details")
    func oneLine() {
        let failure = QueryFailure(message: "no such table: prodcts")
        #expect(failure.primary == "no such table: prodcts")
        #expect(failure.details == nil)
        #expect(failure.presentation.title == failure.title)
        #expect(failure.presentation.message == failure.primary)
    }
}
