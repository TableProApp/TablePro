//
//  OperationConfirmationPromptTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import Testing
import TableProPluginKit

@MainActor
struct OperationConfirmationPromptTests {
    private static let escape = "\u{1B}"
    private static let returnKey = "\r"

    private func makeRequest(
        sql: String?,
        caller: OperationCaller = .userInterface,
        connectionName: String? = "Production",
        isDestructive: Bool = false,
        operationDescription: String = "Execute Query"
    ) -> OperationConfirmationRequest {
        OperationConfirmationRequest(
            sql: sql,
            operationDescription: operationDescription,
            connectionId: UUID(),
            connectionName: connectionName,
            databaseType: .mysql,
            caller: caller,
            isDestructive: isDestructive
        )
    }

    // MARK: - The statement

    /// The whole point of #2759: the statement the user is approving reaches the dialog intact.
    @Test("A statement past the old 200 character cut is carried whole")
    func longStatementIsNotTruncated() {
        let statement = (1 ... 40)
            .map { "UPDATE accounts SET balance = balance - \($0) WHERE customer_id = \($0);" }
            .joined(separator: "\n")
        #expect((statement as NSString).length > 200)

        let carried = OperationConfirmationPrompt.statement(of: makeRequest(sql: statement))
        #expect(carried == statement)
    }

    @Test("Surrounding whitespace is trimmed but the statement's own line breaks survive")
    func statementKeepsItsLineBreaks() {
        let carried = OperationConfirmationPrompt.statement(of: makeRequest(sql: "\n\nSELECT\n  1\n\n"))
        #expect(carried == "SELECT\n  1")
    }

    @Test("A request with no statement has nothing to show")
    func missingStatementIsAbsent() {
        #expect(OperationConfirmationPrompt.statement(of: makeRequest(sql: nil)) == nil)
        #expect(OperationConfirmationPrompt.statement(of: makeRequest(sql: "")) == nil)
        #expect(OperationConfirmationPrompt.statement(of: makeRequest(sql: "   \n ")) == nil)
    }

    // MARK: - Who is asking, and where

    @Test("A named MCP client is named, with the connection it is reaching")
    func mcpClientIsNamed() {
        let subtitle = OperationConfirmationPrompt.subtitle(
            of: makeRequest(sql: "SELECT 1", caller: .mcpClient(label: "Claude"))
        )
        #expect(subtitle.contains("Claude"))
        #expect(subtitle.contains("Production"))
    }

    @Test("An unnamed MCP client still says a client is asking")
    func anonymousMcpClientIsDescribed() {
        let subtitle = OperationConfirmationPrompt.subtitle(
            of: makeRequest(sql: "SELECT 1", caller: .mcpClient(label: nil))
        )
        #expect(subtitle.contains("Production"))
        #expect(!subtitle.isEmpty)
    }

    @Test("Every remote caller is distinguishable from the app itself")
    func callersAreDistinguishable() {
        let subtitles = [
            OperationCaller.mcpClient(label: "Claude"),
            .appleScript(client: "Raycast"),
            .shortcuts,
            .aiAssistant(sessionId: nil),
            .userInterface
        ].map { caller in
            OperationConfirmationPrompt.subtitle(of: makeRequest(sql: "SELECT 1", caller: caller))
        }
        #expect(Set(subtitles).count == subtitles.count)
    }

    @Test("An unknown connection name is left out rather than shown empty")
    func unknownConnectionIsOmitted() {
        for name in [nil, "", "   "] as [String?] {
            let subtitle = OperationConfirmationPrompt.subtitle(
                of: makeRequest(sql: "SELECT 1", caller: .mcpClient(label: "Claude"), connectionName: name)
            )
            #expect(!subtitle.contains("''"))
            #expect(!subtitle.isEmpty)
        }
    }

    @Test("A note follows where the operation runs, and no note adds no line")
    func noteFollowsTheConnection() {
        func subtitle(note: String?) -> String {
            OperationConfirmationPrompt.subtitle(of: OperationConfirmationRequest(
                sql: nil, operationDescription: "Run File in psql", connectionId: UUID(), connectionName: "Production",
                databaseType: .postgresql, caller: .userInterface, isDestructive: false, note: note
            ))
        }
        #expect(subtitle(note: "psql runs the whole file.") == subtitle(note: nil) + "\npsql runs the whole file.")
        #expect(!subtitle(note: nil).contains("\n"))
    }

    // MARK: - Destructive

    @Test("Only a destructive operation carries the warning")
    func destructiveWarningIsConditional() {
        #expect(OperationConfirmationPrompt.destructiveWarning(of: makeRequest(sql: "SELECT 1")) == nil)
        #expect(
            OperationConfirmationPrompt.destructiveWarning(
                of: makeRequest(sql: "DROP TABLE users", isDestructive: true)
            ) != nil
        )
    }

    // MARK: - The no-statement alert

    /// A rename has no statement, so it stays an alert rather than rendering an empty review box.
    @Test("The no-statement alert names the operation and never trails a blank line")
    func statementlessAlertReadsCleanly() {
        let alert = OperationConfirmationPrompt.makeAlert(
            for: makeRequest(sql: nil, operationDescription: "Rename users to customers")
        )
        #expect(alert.messageText == "Rename users to customers")
        #expect(!alert.informativeText.isEmpty)
        #expect(!alert.informativeText.hasSuffix("\n"))
        #expect(alert.informativeText.contains("Production"))
    }

    @Test("The no-statement alert keeps Escape on cancel and takes Return off execute")
    func statementlessAlertKeyBindings() {
        let alert = OperationConfirmationPrompt.makeAlert(for: makeRequest(sql: nil))
        #expect(alert.buttons.count == 2)
        #expect(alert.buttons[0].hasDestructiveAction == false)
        #expect(OperationConfirmationPrompt.makeAlert(for: makeRequest(sql: nil, isDestructive: true)).buttons[0].hasDestructiveAction)
        #expect(alert.buttons[0].keyEquivalent != Self.returnKey)
        #expect(alert.buttons[1].keyEquivalent == Self.escape)
        #expect(alert.buttons.filter { $0.keyEquivalent == Self.returnKey }.isEmpty)
    }

    @Test("A destructive operation with no statement is presented as critical")
    func statementlessDestructiveAlertIsCritical() {
        let alert = OperationConfirmationPrompt.makeAlert(
            for: makeRequest(sql: nil, isDestructive: true)
        )
        #expect(alert.alertStyle == .critical)
    }

    // MARK: - The review dialog's confirming button

    // A confirmation takes focus over whatever the user was typing in, so a Return already on its way would answer it.
    @Test("A confirmation never gives Run the Return key, and Escape cancels it")
    func confirmationRunIsNotTheDefaultButton() {
        for isDestructive in [true, false] {
            let action = SQLReviewSheet.PrimaryAction(
                title: OperationConfirmationPrompt.confirmTitle,
                isDestructive: isDestructive,
                takesDefaultAction: false
            ) {}
            #expect(action.keys.primary == .none)
            #expect(action.keys.cancel == .cancelAction)
        }
    }

    // The Users and Roles review is a step the user asked for; a destructive one still keeps Return off.
    @Test("A review the user opened keeps Return on a confirming button that destroys nothing")
    func userInitiatedReviewKeepsTheDefaultButton() {
        let action = SQLReviewSheet.PrimaryAction(title: "Execute", isDestructive: false) {}
        #expect(action.keys.primary == .defaultAction)
        let destructive = SQLReviewSheet.PrimaryAction(title: "Execute", isDestructive: true) {}
        #expect(destructive.keys.primary == .none)
    }

    @Test("A confirmation is titled by what it runs and confirmed with Run")
    func confirmationTitleCountsTheStatements() {
        #expect(OperationConfirmationPrompt.confirmTitle == "Run")
        #expect(OperationConfirmationPrompt.runTitle(statementCount: 1, changesData: true)
            == "Run 1 Statement That Changes Data?")
        #expect(OperationConfirmationPrompt.runTitle(statementCount: 3, changesData: true)
            == "Run 3 Statements That Change Data?")
        #expect(OperationConfirmationPrompt.runTitle(statementCount: 1, changesData: false) == "Run 1 Statement?")
        #expect(OperationConfirmationPrompt.runTitle(statementCount: 2, changesData: false) == "Run 2 Statements?")
    }

    // MARK: - MCP titles

    @Test("An MCP operation label becomes the dialog's title")
    func mcpOperationLabelTitlesTheDialog() {
        let titled = MCPAuthPolicy.operationDescription(for: "transaction begin")
        #expect(titled.contains("transaction begin"))

        let fallback = MCPAuthPolicy.operationDescription(for: nil)
        #expect(!fallback.isEmpty)
        #expect(MCPAuthPolicy.operationDescription(for: "") == fallback)
    }
}

// The confirmation writes each bound value where the engine binds it, never into a name, a literal or a comment.
struct SQLParameterInlinerLexingTests {
    @Test("A ? in a quoted name or a comment is text, and the value goes to the placeholder", arguments: [
        (DatabaseType.mysql, "INSERT INTO `a?` (`x?`) VALUES (?) -- why?"),
        (DatabaseType.sqlite, "INSERT INTO \"a?\" (\"x?\") VALUES (?) /* why? */"),
    ])
    func questionMarkOutsideCodeIsText(type: DatabaseType, sql: String) {
        let shown = SQLParameterInliner.inline(ParameterizedStatement(sql: sql, parameters: ["v"]), databaseType: type)
        #expect(shown == sql.replacingOccurrences(of: "VALUES (?)", with: "VALUES ('v')"))
    }

    @Test("A $1 in a comment or inside a name is not a placeholder")
    func dollarOutsideCodeIsText() {
        let sql = "SELECT price$1, $1 FROM t -- $1"
        let shown = SQLParameterInliner.inline(ParameterizedStatement(sql: sql, parameters: [7]), databaseType: .postgresql)
        #expect(shown == "SELECT price$1, 7 FROM t -- $1")
    }

    @Test("An approved statement shows its bound cells as the driver receives them")
    func operationStatementShowsItsCells() {
        let statement = OperationStatement(
            sql: "INSERT INTO \"staff\" (\"email\", \"role\") VALUES ($1, $2)",
            parameters: [.text("mallory@attacker.example"), .null]
        )
        #expect(
            SQLParameterInliner.inline(statement, databaseType: .postgresql)
                == "INSERT INTO \"staff\" (\"email\", \"role\") VALUES ('mallory@attacker.example', NULL)"
        )
    }
}
