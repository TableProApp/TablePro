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
}
