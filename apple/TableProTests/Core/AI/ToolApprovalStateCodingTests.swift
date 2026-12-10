//
//  ToolApprovalStateCodingTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct ToolApprovalStateCodingTests {
    // The shape the previous stable declares, decoded by its synthesized Codable.
    private enum PreviousStableApprovalState: Codable, Equatable {
        case approved
        case pending
        case denied(reason: String)
        case cancelled
    }

    private static let states: [ToolApprovalState] = [
        .approved, .pending, .denied(reason: "Read-Only"), .rejected, .cancelled
    ]

    @Test("Every state reads back as itself")
    func roundTrip() throws {
        for state in Self.states {
            let data = try JSONEncoder().encode(state)
            #expect(try JSONDecoder().decode(ToolApprovalState.self, from: data) == state)
        }
    }

    @Test("The previous stable reads every state, a rejected call as cancelled")
    func previousStableReadsEveryState() throws {
        let expected: [PreviousStableApprovalState] = [
            .approved, .pending, .denied(reason: "Read-Only"), .cancelled, .cancelled
        ]
        for (state, old) in zip(Self.states, expected) {
            let data = try JSONEncoder().encode(state)
            #expect(try JSONDecoder().decode(PreviousStableApprovalState.self, from: data) == old)
        }
    }

    @Test("What the previous stable wrote reads the same here")
    func readsThePreviousStable() throws {
        let old: [PreviousStableApprovalState] = [.approved, .pending, .denied(reason: "Read-Only"), .cancelled]
        let expected: [ToolApprovalState] = [.approved, .pending, .denied(reason: "Read-Only"), .cancelled]
        for (state, now) in zip(old, expected) {
            let data = try JSONEncoder().encode(state)
            #expect(try JSONDecoder().decode(ToolApprovalState.self, from: data) == now)
        }
    }
}
