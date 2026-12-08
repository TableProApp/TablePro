//
//  ChatToolCallIndexTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProMCP
import Testing

@MainActor
struct ChatToolCallIndexTests {
    @Test("A call card finds the result that answered it")
    func callFindsItsResult() {
        let call = ChatContentBlock.toolUse(ToolUseBlock(id: "call_0", name: "execute_query", input: .object([:])))
        let result = ToolResultBlock(toolUseId: "call_0", content: #"{"rows":[]}"#)
        let turns = [
            ChatTurn(role: .assistant, blocks: [call]),
            ChatTurn(role: .user, blocks: [.toolResult(result)]),
        ]

        #expect(ChatToolCallIndex(turns: turns).result(answering: call.id) == result)
    }

    // Providers that number each round's calls from call_0 would otherwise show the second round's rows on the first.
    @Test("Two rounds that reuse a call id each keep their own result")
    func reusedCallIdsStayApart() {
        let first = ChatContentBlock.toolUse(ToolUseBlock(id: "call_0", name: "execute_query", input: .object([:])))
        let second = ChatContentBlock.toolUse(ToolUseBlock(id: "call_0", name: "execute_query", input: .object([:])))
        let firstResult = ToolResultBlock(toolUseId: "call_0", content: "first")
        let secondResult = ToolResultBlock(toolUseId: "call_0", content: "second")
        let turns = [
            ChatTurn(role: .assistant, blocks: [first]),
            ChatTurn(role: .user, blocks: [.toolResult(firstResult)]),
            ChatTurn(role: .assistant, blocks: [second]),
            ChatTurn(role: .user, blocks: [.toolResult(secondResult)]),
        ]
        let index = ChatToolCallIndex(turns: turns)

        #expect(index.result(answering: first.id) == firstResult)
        #expect(index.result(answering: second.id) == secondResult)
    }

    @Test("A call still waiting has no result")
    func unansweredCallHasNoResult() {
        let call = ChatContentBlock.toolUse(ToolUseBlock(id: "call_0", name: "execute_query", input: .object([:])))

        #expect(ChatToolCallIndex(turns: [ChatTurn(role: .assistant, blocks: [call])]).result(answering: call.id) == nil)
    }
}
