//
//  ChatToolCallIndex.swift
//  TablePro
//

import Foundation

// Which result answers each tool call. Several providers number every round's calls from `call_0`, so a result is
// matched to the nearest earlier call with its id that is still unanswered, never by id alone.
internal struct ChatToolCallIndex: Equatable {
    private var results: [UUID: ToolResultBlock] = [:]

    internal init() {}

    @MainActor
    internal init(turns: [ChatTurn]) {
        var open: [String: UUID] = [:]
        for turn in turns {
            for block in turn.blocks {
                switch block.kind {
                case .toolUse(let use):
                    open[use.id] = block.id
                case .toolResult(let result):
                    guard let callBlockId = open.removeValue(forKey: result.toolUseId) else { continue }
                    results[callBlockId] = result
                default:
                    continue
                }
            }
        }
    }

    // Keyed by the call's content block, since a provider's call id repeats across rounds.
    internal func result(answering callBlockId: UUID) -> ToolResultBlock? {
        results[callBlockId]
    }
}
