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
        #expect(ChatToolTitle.status(for: .pending) == "Needs Your Approval")
        #expect(ChatToolTitle.status(for: .denied(reason: "Read-Only")) == "Blocked")
        #expect(ChatToolTitle.status(for: .cancelled) == "Cancelled")
    }

    @Test("A call that ran and failed reads Failed with the server's words; a success says nothing")
    func failedCallShowsItsError() {
        let failed = ToolResultBlock(toolUseId: "call_1", content: "Error: query_failed: no such column: total", isError: true)
        let succeeded = ToolResultBlock(toolUseId: "call_1", content: "{\"rows\":[]}")

        #expect(ChatToolTitle.status(for: .approved, result: failed) == "Failed")
        #expect(ChatToolTitle.failure(for: .approved, result: failed) == "no such column: total")
        #expect(ChatToolTitle.status(for: .approved, result: succeeded) == nil)
        #expect(ChatToolTitle.failure(for: .approved, result: succeeded) == nil)
        #expect(ChatToolTitle.failure(for: .approved, result: nil) == nil)
    }

    @Test("A refused call shows why; a rejected one reads Rejected, not Cancelled")
    func refusedAndRejectedCalls() {
        let refusal = "TablePro's Safe Mode is set to read-only for this connection."
        #expect(ChatToolTitle.failure(for: .denied(reason: refusal), result: nil) == refusal)
        #expect(ChatToolTitle.status(for: .rejected) == "Rejected")
        #expect(ChatToolTitle.failure(for: .rejected, result: nil) == nil)
        #expect(ChatToolTitle.failure(for: .cancelled, result: nil) == nil)
    }
}
