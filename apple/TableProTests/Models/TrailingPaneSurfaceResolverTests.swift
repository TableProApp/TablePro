//
//  TrailingPaneSurfaceResolverTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct TrailingPaneSurfaceResolverTests {
    @Test("The pane draws the surface the user chose")
    func honoursTheStoredSurface() {
        #expect(TrailingPaneSurfaceResolver.resolve(stored: .inspector, isAIEnabled: true) == .inspector)
        #expect(TrailingPaneSurfaceResolver.resolve(stored: .assistant, isAIEnabled: true) == .assistant)
    }

    // The stored value is restored per connection without anything asking whether the surface still exists.
    @Test("With AI off, every surface resolves to the inspector", arguments: TrailingPaneSurface.allCases)
    func aiOffFallsBackToTheInspector(stored: TrailingPaneSurface) {
        #expect(TrailingPaneSurfaceResolver.resolve(stored: stored, isAIEnabled: false) == .inspector)
    }

    @Test("The header offers the Assistant only with AI on")
    func selectableFollowsTheSetting() {
        #expect(TrailingPaneSurfaceResolver.selectable(isAIEnabled: true) == [.inspector, .assistant])
        #expect(TrailingPaneSurfaceResolver.selectable(isAIEnabled: false) == [.inspector])
    }

    @Test("A resolved surface is one the header offers")
    func resolvedSurfaceIsOffered() {
        for aiEnabled in [true, false] {
            for stored in TrailingPaneSurface.allCases {
                let resolved = TrailingPaneSurfaceResolver.resolve(stored: stored, isAIEnabled: aiEnabled)
                #expect(TrailingPaneSurfaceResolver.selectable(isAIEnabled: aiEnabled).contains(resolved))
            }
        }
    }

    @Test("Only a surface the setting allows is drawn when asked for")
    func drawsOnlyWhatTheSettingAllows() {
        for aiEnabled in [true, false] {
            for surface in TrailingPaneSurface.allCases {
                let drawn = TrailingPaneSurfaceResolver.resolve(stored: surface, isAIEnabled: aiEnabled)
                #expect(
                    TrailingPaneSurfaceResolver.draws(surface, isAIEnabled: aiEnabled) == (drawn == surface),
                    "ai=\(aiEnabled) \(surface)"
                )
            }
        }
        #expect(!TrailingPaneSurfaceResolver.draws(.assistant, isAIEnabled: false))
    }
}
