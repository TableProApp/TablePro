//
//  ToolApprovalActionsRowTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProMCP
import TableProTestSupport
import Testing

@MainActor
struct ToolApprovalActionsRowTests {
    @Test("A destructive statement's Run never takes Return, and Escape still rejects it")
    func destructiveRunTakesNoReturn() {
        let destructive = ToolApprovalActionsRow.keys(takesKeyboard: true, isDestructive: true)
        #expect(destructive.run == .none)
        #expect(destructive.reject == .cancelAction)

        let write = ToolApprovalActionsRow.keys(takesKeyboard: true, isDestructive: false)
        #expect(write.run == .defaultAction)
        #expect(write.reject == .cancelAction)
    }

    @Test("A card that is not the first one waiting takes no key at all")
    func laterCardsTakeNoKeys() {
        for isDestructive in [false, true] {
            let keys = ToolApprovalActionsRow.keys(takesKeyboard: false, isDestructive: isDestructive)
            #expect(keys.run == .none)
            #expect(keys.reject == .none)
        }
    }

    @Test("Always Allow says which tool it covers and where, by the tool's title rather than its code name")
    func alwaysAllowNamesItsScope() {
        for connectionName in ["Shop", nil] {
            let texts = [
                ToolApprovalActionsRow.standingGrantScope(toolName: "execute_query", connectionName: connectionName),
                ToolApprovalActionsRow.alwaysAllowLabel(toolName: "execute_query", connectionName: connectionName),
            ]
            for text in texts {
                #expect(text.contains(ChatToolTitle.title(forTool: "execute_query")), "\(text)")
                #expect(!text.contains("execute_query"), "\(text)")
                #expect(text.contains("Shop") == (connectionName != nil), "\(text)")
            }
        }
    }

    @Test("An outside server's tool keeps Always Allow without the line on what it covers, since it asks every time")
    func outsideToolsShowNoScope() {
        for connectionName in ["Shop", nil] {
            let builtIn = ToolApprovalActionsRow.alwaysAllowTexts(
                toolName: "execute_query", connectionName: connectionName, coversLaterCalls: true
            )
            #expect(builtIn.scope != nil)

            let outside = ToolApprovalActionsRow.alwaysAllowTexts(
                toolName: "search_issues", connectionName: connectionName, coversLaterCalls: false
            )
            #expect(outside.scope == nil)
            #expect(outside.help.contains("search_issues"))
            #expect(outside.label == outside.help)
        }
    }

    @Test("Reject is recorded as Rejected and the model hears the person rejected the call")
    func rejectIsRecordedAsRejected() async throws {
        let registry = ChatToolRegistry()
        registry.registerBuiltIn(ConfirmDestructiveOperationChatTool())
        let viewModel = AIChatViewModel()
        let assistant = ChatTurn(role: .assistant, blocks: [], modelId: "test-model", providerId: nil)
        viewModel.messages.append(assistant)
        let sessionId = viewModel.sessionId
        let call = ToolUseBlock(
            id: "call_1",
            name: ConfirmDestructiveOperationChatTool().name,
            input: .object(["query": .string("DROP TABLE orders")])
        )

        let approvals = Task {
            await viewModel.resolveAndAwaitApprovals(assembledBlocks: [call], assistantID: assistant.id, registry: registry)
        }
        try await waitUntil { ToolApprovalCenter.shared.isAwaiting(sessionId: sessionId, toolUseId: "call_1") }
        ToolApprovalCenter.shared.resolve(sessionId: sessionId, toolUseId: "call_1", decision: .reject)
        let resolved = await approvals.value

        let states = resolved.blocks.map { $0.approvalState }
        #expect(states == [.rejected])
        let replies = AIChatViewModel.synthesizeResults(for: resolved.blocks, executed: []).map { $0.content }
        #expect(replies == [ChatToolCallRepair.rejectedContent])
    }
}
