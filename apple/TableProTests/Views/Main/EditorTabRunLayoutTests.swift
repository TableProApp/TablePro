//
//  EditorTabRunLayoutTests.swift
//  TableProTests
//

import CoreGraphics
import Foundation
@testable import TablePro
import Testing

struct EditorTabRunLayoutTests {
    private static let minimum = EditorTabStripLayout.minimumTabWidth

    @Test("Tabs that fit share the viewport equally and do not scroll")
    func tabsThatFitShareTheViewport() {
        let run = EditorTabRunLayout(viewportWidth: 1_180, count: 4)

        #expect(run.tabWidth == 295)
        #expect(run.contentWidth == 1_180)
        #expect(run.maximumOffset == 0)
        #expect(run.frames.map(\.width) == [295, 295, 295, 295])
    }

    @Test("Tabs stop shrinking at the minimum and the content runs past the viewport")
    func crowdedTabsScroll() {
        let run = EditorTabRunLayout(viewportWidth: 600, count: 10)

        #expect(run.tabWidth == Self.minimum)
        #expect(run.contentWidth == Self.minimum * 10)
        #expect(run.maximumOffset == Self.minimum * 10 - 600)
    }

    @Test("An empty run has no frames and nowhere to scroll")
    func emptyRun() {
        let run = EditorTabRunLayout(viewportWidth: 600, count: 0)

        #expect(run.frames.isEmpty)
        #expect(run.maximumOffset == 0)
    }

    @Test("Neighbouring tabs share an edge")
    func tabsLeaveNoGaps() {
        let frames = EditorTabRunLayout(viewportWidth: 600, count: 14).frames

        for (leading, trailing) in zip(frames, frames.dropFirst()) {
            #expect(leading.maxX == trailing.minX)
        }
    }

    // Twelve tabs in a narrow window scroll as a plain run; nothing narrows, fades or stacks at the clipped edges.
    @Test("Every tab keeps the minimum width however far the run reaches past the viewport", arguments: [12, 40])
    func crowdedTabsKeepTheirWidth(count: Int) {
        let frames = EditorTabRunLayout(viewportWidth: 600, count: count).frames

        #expect(frames.allSatisfy { $0.width == Self.minimum })
        #expect(frames.last?.maxX == Self.minimum * CGFloat(count))
    }

    @Test("A point on a tab resolves to that tab's slot")
    func pointResolvesToItsSlot() {
        let run = EditorTabRunLayout(viewportWidth: 600, count: 10)

        for (index, frame) in run.frames.enumerated() {
            let location = run.slotLocation(ofContentX: frame.midX)
            #expect(Int(location / run.tabWidth) == index, "tab \(index) resolved to \(location)")
        }
    }

    @Test("A point past either end resolves to that end of the run")
    func pointsPastTheEndsClamp() {
        let run = EditorTabRunLayout(viewportWidth: 600, count: 10)

        #expect(run.slotLocation(ofContentX: -20) == 0)
        #expect(run.slotLocation(ofContentX: 5_000) == run.contentWidth)
    }

    @Test("An elastic overscroll clamps to the nearest real offset")
    func overscrollClamps() {
        let run = EditorTabRunLayout(viewportWidth: 600, count: 14)

        #expect(run.clamped(offset: -40) == 0)
        #expect(run.clamped(offset: run.maximumOffset + 40) == run.maximumOffset)
    }

    @Test("Revealing a tab scrolls it fully into view from either side", arguments: [0, 5, 13])
    func revealShowsTheTab(index: Int) {
        let run = EditorTabRunLayout(viewportWidth: 800, count: 14)
        let frame = run.frames[index]

        for start in [0, run.maximumOffset / 2, run.maximumOffset] {
            let offset = run.revealOffset(forTabAt: index, from: start)
            #expect(frame.minX >= offset)
            #expect(frame.maxX <= offset + 800)
        }
    }

    @Test("A tab already showing does not move the run")
    func revealLeavesAVisibleTabAlone() {
        let run = EditorTabRunLayout(viewportWidth: 1_200, count: 14)
        let offset = run.maximumOffset / 2
        let index = Int((offset + 600) / run.tabWidth)

        #expect(run.revealOffset(forTabAt: index, from: offset) == offset)
    }

    @Test("A run that fits never scrolls to reveal")
    func revealOnARunThatFits() {
        let run = EditorTabRunLayout(viewportWidth: 1_200, count: 4)

        #expect(run.revealOffset(forTabAt: 3, from: 0) == 0)
    }
}
