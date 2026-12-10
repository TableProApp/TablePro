//
//  ChatToolTitleTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProMCP
import Testing

struct ChatToolTitleTests {
    @Test("Each built-in tool's card says what it does, not its wire name")
    @MainActor
    func builtInToolsHaveTitles() {
        for tool in ChatToolBootstrap.makeTools() {
            let title = ChatToolTitle.title(forTool: tool.name, input: .object([:]))
            #expect(title != tool.name, "\(tool.name)")
            #expect(!title.contains("_"), "\(tool.name)")
        }
    }

    @Test("A table tool names the table it reads")
    func tableToolNamesItsTable() {
        let input = JsonValue.object(["table": .string("orders")])

        #expect(ChatToolTitle.title(forTool: "describe_table", input: input) == "Describe orders")
        #expect(ChatToolTitle.title(forTool: "get_table_ddl", input: input) == "Read the Definition of orders")
        #expect(ChatToolTitle.title(forTool: "describe_table", input: .object(["table": .string("  ")])) == "Describe a Table")
    }

    @Test("A tool from an outside server keeps the name it was registered with")
    func outsideToolKeepsItsName() {
        #expect(ChatToolTitle.title(forTool: "github__search_issues", input: .null) == "github__search_issues")
    }

    @Test("Only a call that did not simply run carries a status")
    func statusFollowsApproval() {
        #expect(ChatToolTitle.status(for: .approved) == nil)
        #expect(ChatToolTitle.status(for: .pending)?.title == "Waiting for You")
        #expect(ChatToolTitle.status(for: .denied(reason: "Read-Only"))?.title == "Blocked")
        #expect(ChatToolTitle.status(for: .cancelled)?.title == "Cancelled")
    }

    @Test("A call that ran and failed reads Failed with the server's words; a success says nothing")
    func failedCallShowsItsError() {
        let failed = ToolResultBlock(toolUseId: "call_1", content: "Error: query_failed: no such column: total", isError: true)
        let succeeded = ToolResultBlock(toolUseId: "call_1", content: "{\"rows\":[]}")

        #expect(ChatToolTitle.status(for: .approved, result: failed) == .failed)
        #expect(ChatToolTitle.failure(for: .approved, result: failed) == "no such column: total")
        #expect(ChatToolTitle.status(for: .approved, result: succeeded) == nil)
        #expect(ChatToolTitle.failure(for: .approved, result: succeeded) == nil)
        #expect(ChatToolTitle.failure(for: .approved, result: nil) == nil)
    }

    @Test("A refused call shows why; a rejected one reads Rejected, not Cancelled")
    func refusedAndRejectedCalls() {
        let refusal = "TablePro's Safe Mode is set to read-only for this connection."
        #expect(ChatToolTitle.failure(for: .denied(reason: refusal), result: nil) == refusal)
        #expect(ChatToolTitle.status(for: .rejected)?.title == "Rejected")
        #expect(ChatToolTitle.failure(for: .rejected, result: nil) == nil)
        #expect(ChatToolTitle.failure(for: .cancelled, result: nil) == nil)
    }

    @Test("A statement's card is titled by what it does and the table it touches", arguments: [
        ("SELECT id, status FROM orders ORDER BY placed_at DESC LIMIT 5", "Read orders"),
        ("select * from \"order_items\" join orders on orders.id = order_items.order_id", "Read order_items"),
        ("DELETE FROM audit_log WHERE created_at < '2024-01-01'", "Change Data in audit_log"),
        ("UPDATE customers SET name = 'A' WHERE id = 1", "Change Data in customers"),
        ("INSERT INTO categories (name) VALUES ('Desks')", "Change Data in categories"),
        ("TRUNCATE TABLE audit_log", "Change Data in audit_log"),
        ("DROP TABLE audit_log", "Change the Structure of audit_log"),
        ("DROP TABLE IF EXISTS shop.audit_log", "Change the Structure of audit_log"),
        ("CREATE VIEW recent_orders AS SELECT * FROM orders", "Change the Structure of recent_orders"),
        ("ALTER TABLE orders ADD COLUMN note text", "Change the Structure of orders"),
        ("GRANT SELECT ON orders TO analyst", "Change Permissions"),
        ("-- tidy up\nDELETE FROM audit_log", "Change Data in audit_log"),
        ("WITH old AS (SELECT id FROM audit_log WHERE created_at < now()) DELETE FROM audit_log WHERE id IN (SELECT id FROM old)", "Change Data in audit_log"),
        ("WITH recent AS (SELECT * FROM orders) SELECT * FROM recent", "Read orders"),
        ("VACUUM", "Run a Statement"),
    ])
    func statementTitles(statement: String, expected: String) {
        #expect(ChatToolTitle.title(forTool: "execute_query", input: .object(["query": .string(statement)])) == expected)
    }

    @Test("The destructive path is titled by its statement too, and an empty query keeps the tool's own title")
    func destructiveAndEmptyStatements() {
        let drop = JsonValue.object(["query": .string("DROP TABLE audit_log")])
        #expect(ChatToolTitle.title(forTool: "confirm_destructive_operation", input: drop) == "Change the Structure of audit_log")
        #expect(ChatToolTitle.title(forTool: "execute_query", input: .object(["query": .string("  ")])) == "Run a Query")
        #expect(ChatToolTitle.title(forTool: "confirm_destructive_operation", input: .object([:])) == "Run a Destructive Statement")
    }

    @Test("Every status reads as a symbol and words")
    func statusSymbols() {
        let all: [ChatToolStatus] = [.waiting, .blocked, .rejected, .cancelled, .failed]
        #expect(Set(all.map { $0.systemImage }).count == all.count)
        #expect(all.allSatisfy { !$0.title.isEmpty })
    }

    @Test("A file database is named by its file, with the path kept for help")
    func targetRows() {
        let rows = ChatToolTargetRow.rows(connection: "Shop (SQLite)", database: "/Users/me/data/shop.sqlite", schema: nil)
        #expect(rows.map { $0.value } == ["Shop (SQLite)", "shop.sqlite"])
        #expect(rows.last?.help == "/Users/me/data/shop.sqlite")

        let server = ChatToolTargetRow.rows(connection: "Shop", database: "shop", schema: "public")
        #expect(server.map { $0.label } == ["Connection", "Database", "Schema"])
        #expect(server.allSatisfy { $0.help == nil })
        #expect(ChatToolTargetRow.rows(connection: nil, database: "", schema: "").isEmpty)
    }

    @Test("A statement card lists the other arguments it was given, not the statement or the scope again")
    func argumentRows() {
        let input = JsonValue.object([
            "query": .string("SELECT 1"), "database": .string("shop"), "schema": .string("public"),
            "max_rows": .int(100), "timeout_seconds": .int(30), "confirmation_phrase": .string("I understand")
        ])
        let rows = ChatToolTargetRow.argumentRows(input)
        #expect(rows.map { $0.label } == ["confirmation_phrase", "max_rows", "timeout_seconds"])
        #expect(rows.map { $0.value } == ["I understand", "100", "30"])
        #expect(ChatToolTargetRow.argumentRows(.null).isEmpty)

        let nested = ChatToolTargetRow.argumentRows(.object([
            "query": .string("SELECT $1"), "parameters": .array([.int(1), .string("a")])
        ]))
        #expect(nested.map { $0.value } == ["[1,\"a\"]"])
    }
}
