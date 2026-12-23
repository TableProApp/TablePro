//
//  SQLReviewSheetTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct SQLReviewSheetTests {
    @Test("Small SQL renders with tree-sitter")
    func smallContentUsesRich() {
        let result = SQLReviewSheet.build(
            statements: ["SELECT 1;"],
            databaseType: .mysql
        )
        #expect(result.mode == .rich)
        #expect(result.display == result.full)
        #expect(result.full == "SELECT 1;")
    }

    @Test("Medium SQL (8K-20K) bypasses tree-sitter")
    func mediumContentUsesPlain() {
        let statement = "SELECT * FROM users WHERE " + Array(repeating: "id = 'x' OR ", count: 800).joined() + "1=1;"
        #expect(statement.count > SQLReviewSheet.treeSitterCutoff)
        #expect(statement.count <= SQLReviewSheet.maxDisplayChars)

        let result = SQLReviewSheet.build(
            statements: [statement],
            databaseType: .mysql
        )
        #expect(result.mode == .plain)
        #expect(result.display == result.full)
    }

    @Test("Huge SQL (>20K) truncated with notice")
    func hugeContentTruncated() {
        let statement = "SELECT * FROM users WHERE " + Array(repeating: "id = 'x' OR ", count: 5_000).joined() + "1=1;"
        #expect(statement.count > SQLReviewSheet.maxDisplayChars)

        let result = SQLReviewSheet.build(
            statements: [statement],
            databaseType: .mysql
        )
        #expect(result.mode == .truncated)
        #expect(result.display.count < result.full.count)
        #expect(result.display.contains("more characters not shown"))
        #expect(result.full == (statement.hasSuffix(";") ? statement : statement + ";"))
    }

    @Test("Multiple statements joined with double newline and trailing semicolons")
    func joinsStatements() {
        let result = SQLReviewSheet.build(
            statements: ["DELETE FROM a WHERE id = 1", "DELETE FROM b WHERE id = 2;"],
            databaseType: .mysql
        )
        #expect(result.full == "DELETE FROM a WHERE id = 1;\n\nDELETE FROM b WHERE id = 2;")
        #expect(result.mode == .rich)
    }

    @Test("MongoDB OID is converted to ObjectId() shell syntax")
    func mongodbOidConversion() {
        let mql = #"{"_id": {"$oid": "507f1f77bcf86cd799439011"}}"#
        let converted = SQLReviewSheet.convertExtendedJsonToShellSyntax(mql)
        #expect(converted == #"{"_id": ObjectId("507f1f77bcf86cd799439011")}"#)
    }

    @Test("Truncation note reports exact remaining character count")
    func truncationCountAccurate() {
        let body = String(repeating: "a", count: SQLReviewSheet.maxDisplayChars + 500)
        let result = SQLReviewSheet.build(
            statements: [body],
            databaseType: .mysql
        )
        // full = body + ";" (build appends if missing) → 500 + 1 = 501 extra chars
        #expect(result.display.contains("501 more characters"))
    }

    /// A preview may make MQL easier to read. A confirmation may not: the user is agreeing to the
    /// text in front of them, so it has to be the text that runs.
    @Test("Verbatim mode leaves MongoDB Extended JSON and the terminator alone")
    func verbatimModeDoesNotRewrite() {
        let statement = #"db.users.deleteOne({"_id": {"$oid": "507f1f77bcf86cd799439011"}})"#
        let result = SQLReviewSheet.build(
            statements: [statement],
            databaseType: .mongodb,
            verbatim: true
        )
        #expect(result.full == statement)
        #expect(result.display == statement)
        #expect(!result.full.contains("ObjectId("))
        #expect(!result.full.hasSuffix(";"))
    }

    /// A preview may stop early and leave the rest to Copy All. A confirmation may not: a `WHERE`
    /// clause past the cut is exactly the part the user needed to read.
    @Test("A statement past the display cap is still shown whole when it is being confirmed")
    func verbatimModeNeverTruncates() {
        let padding = String(repeating: "a", count: SQLReviewSheet.maxDisplayChars + 5_000)
        let statement = "UPDATE accounts SET note = '\(padding)' WHERE customer_id = 42"
        let result = SQLReviewSheet.build(statements: [statement], databaseType: .mysql, verbatim: true)

        #expect(result.display == result.full)
        #expect(result.full == statement)
        #expect(result.mode != .truncated)
        #expect(result.display.hasSuffix("WHERE customer_id = 42"))
    }

    @Test("A preview past the display cap still truncates and says so")
    func previewModeStillTruncates() {
        let body = String(repeating: "a", count: SQLReviewSheet.maxDisplayChars + 500)
        let result = SQLReviewSheet.build(statements: [body], databaseType: .mysql)
        #expect(result.mode == .truncated)
        #expect(result.display != result.full)
    }

    /// The windowless path holds the main actor inside `NSApp.runModal` until the button resolves
    /// its gate, so a confirmation that deferred the answer to a task would deadlock.
    @Test("A confirmation answers on the button, not on a task")
    func confirmationWorkIsImmediate() {
        var answered = false
        let action = SQLReviewSheet.PrimaryAction(
            title: "Execute",
            isDestructive: false,
            takesDefaultAction: false,
            work: .immediate { answered = true }
        )
        guard case .immediate(let perform) = action.work else {
            Issue.record("a confirmation must answer immediately")
            return
        }
        perform()
        #expect(answered)
    }

    @Test("Applying a plan keeps the asynchronous form")
    func applyWorkStaysAsynchronous() {
        let action = SQLReviewSheet.PrimaryAction(title: "Execute", isDestructive: false) {}
        guard case .asynchronous = action.work else {
            Issue.record("applying a plan runs for as long as the server takes")
            return
        }
    }

    @Test("A preview still rewrites Extended JSON and terminates the statement")
    func previewModeStillRewrites() {
        let statement = #"db.users.deleteOne({"_id": {"$oid": "507f1f77bcf86cd799439011"}})"#
        let result = SQLReviewSheet.build(statements: [statement], databaseType: .mysql)
        #expect(result.full.hasSuffix(";"))
    }

    @Test("A MongoDB preview shows Extended JSON as ObjectId")
    func mongoPreviewWritesShellSyntax() {
        let statement = #"db.users.deleteOne({"_id": {"$oid": "507f1f77bcf86cd799439011"}})"#
        let result = SQLReviewSheet.build(statements: [statement], databaseType: .mongodb)
        #expect(result.full == #"db.users.deleteOne({"_id": ObjectId("507f1f77bcf86cd799439011")});"#)
    }

    @Test("A request body keeps a stored $oid as the JSON it is", arguments: [
        DatabaseType.elasticsearch, .typesense, .weaviate, .qdrant
    ])
    func requestBodyKeepsExtendedJSON(databaseType: DatabaseType) {
        let statement = """
        POST /orders/_doc/1
        {"source": {"$oid": "507f1f77bcf86cd799439011"}}
        """
        let result = SQLReviewSheet.build(statements: [statement], databaseType: databaseType)
        #expect(result.full == statement + ";")
    }

    private func fittedHeight(of statements: [String], within height: CGFloat = 10_000) -> CGFloat {
        let sheet = SQLReviewSheet(
            isPresented: .constant(true),
            statements: statements,
            databaseType: .mysql,
            title: "Run 1 Statement That Changes Data?",
            showsStatementsVerbatim: true,
            primaryAction: SQLReviewSheet.PrimaryAction(
                title: "Run", isDestructive: false, takesDefaultAction: false, work: .immediate {}
            ),
            fillsHeight: false
        )
        let host = NSHostingController(rootView: sheet)
        host.sizingOptions = []
        return host.sizeThatFits(in: NSSize(width: SQLReviewSheet.width, height: height)).height
    }

    // The statement area kept its full height, so at a large editor font on a short screen Run and Cancel left the window.
    @Test("On a short screen the statement area gives way and the review still fits")
    func reviewFitsAShortScreen() {
        let script = (1 ... 400).map { "UPDATE t SET c = \($0) WHERE id = \($0);" }.joined(separator: "\n")
        let natural = fittedHeight(of: [script])
        let budget = natural - 150

        #expect(fittedHeight(of: [script], within: budget) <= budget)
    }

    // P073: the confirmation was a fixed 560 by 460 sheet for one line of SQL.
    @Test("The review grows with its statement and stops growing at a long script")
    func reviewIsSizedByItsStatements() {
        let oneLine = fittedHeight(of: ["DELETE FROM orders WHERE id = 1"])
        let twelveLines = fittedHeight(of: [(1 ... 12).map { "UPDATE t SET c = \($0) WHERE id = \($0);" }.joined(separator: "\n")])
        let script = (1 ... 400).map { "UPDATE t SET c = \($0) WHERE id = \($0);" }
        let long = fittedHeight(of: [script.joined(separator: "\n")])
        let longer = fittedHeight(of: [(script + script).joined(separator: "\n")])

        #expect(oneLine < 460)
        #expect(oneLine < twelveLines)
        #expect(twelveLines < long)
        #expect(long == longer)
        #expect(long < 1_000)
    }

    @Test("Rows count wrapped lines and the blank line between statements, up to the limit")
    func shownRowsCountWrapping() {
        #expect(SQLReviewSheet.shownRowCount(of: ["SELECT 1"], columns: 40, limit: 24) == 1)
        #expect(SQLReviewSheet.shownRowCount(of: [String(repeating: "x", count: 100)], columns: 40, limit: 24) == 3)
        #expect(SQLReviewSheet.shownRowCount(of: ["a\nb", "c"], columns: 40, limit: 24) == 4)
        #expect(SQLReviewSheet.shownRowCount(of: [String(repeating: "a\n", count: 500)], columns: 40, limit: 24) == 24)
    }

    @Test("Empty statement list returns empty display")
    func emptyStatements() {
        let result = SQLReviewSheet.build(statements: [], databaseType: .mysql)
        #expect(result.display.isEmpty)
        #expect(result.full.isEmpty)
        #expect(result.mode == .rich)
    }

    // A Users & Roles review refused as outdated has no statements while the changes stay staged.
    @Test("An empty review that carries a failure does not say nothing is pending", arguments: [
        (nil as String?, true),
        ("Changed on the server", false)
    ])
    func emptyStateFollowsTheFailure(failure: String?, showsEmptyState: Bool) async throws {
        let sheet = SQLReviewSheet(
            isPresented: .constant(true),
            statements: [],
            databaseType: .mysql,
            failure: failure,
            primaryAction: SQLReviewSheet.PrimaryAction(title: "Save Changes", isDestructive: false) {}
        )
        let window = try await HostedAccessibility.host(sheet, showing: "sql-review-execute")
        defer { window.orderOut(nil) }

        #expect((HostedAccessibility.element("sql-review-empty", in: window) != nil) == showsEmptyState)
    }
}
