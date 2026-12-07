//
//  ResultStatusPresentationTests.swift
//  TableProTests
//

import Foundation
import Testing

@testable import TablePro

@MainActor
struct ResultStatusPresentationTests {
    @Test("The regular tier spells the result set chooser out and the compact tier counts in figures")
    func resultSetMenuByTier() {
        #expect(ResultStatusPresentation(tier: .regular).resultSetMenuIsSpelledOut)
        #expect(!ResultStatusPresentation(tier: .compact).resultSetMenuIsSpelledOut)
    }

    // Each tier must differ, or `ViewThatFits` would pick the same row twice.
    @Test("Every tier draws the bar differently")
    func everyTierIsDistinct() {
        let spelledOut = StatusBarTier.allCases.map { ResultStatusPresentation(tier: $0).resultSetMenuIsSpelledOut }
        #expect(Set(spelledOut).count == spelledOut.count)
    }

    // `ViewThatFits` chooses on ideal size, so a width read off the sentence would let a message drop the tier.
    @Test("The readout's ideal width leaves room for the clusters beside it")
    func readoutAllowanceLeavesRoomForTheClusters() {
        let usable = MainSplitViewController.defaultDetailMinThickness
            - StatusBarChrome.horizontalPadding * 2
        #expect(StatusBarLayoutMetrics.readoutIdealWidth < usable)
    }
}
