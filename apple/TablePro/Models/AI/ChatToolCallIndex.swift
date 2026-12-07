//
//  ChatToolCallIndex.swift
//  TablePro
//

import Foundation

// Which call each tool result answers. Several providers number every round's calls from `call_0`, so a result is
// matched to the nearest earlier call with its id that is still unanswered, never by id alone.
internal struct ChatToolCallIndex: Equatable {
    private var calls: [UUID: ToolUseBlock] = [:]

    internal init() {}

    @MainActor
    internal init(turns: [ChatTurn]) {
        var open: [String: ToolUseBlock] = [:]
        for turn in turns {
            for block in turn.blocks {
                switch block.kind {
                case .toolUse(let use):
                    open[use.id] = use
                case .toolResult(let result):
                    guard let use = open.removeValue(forKey: result.toolUseId) else { continue }
                    calls[block.id] = use
                default:
                    continue
                }
            }
        }
    }

    internal func call(answeredBy resultBlockId: UUID) -> ToolUseBlock? {
        calls[resultBlockId]
    }
}
