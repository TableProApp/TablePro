@testable import TableProMobile
import Testing
import UIKit

struct FeatureHighlightsTests {
    @Test("Each release with highlights has three or four, each with its own id and a symbol that exists")
    func highlightsAreComplete() {
        #expect(!FeatureHighlights.releases.isEmpty)
        for (version, highlights) in FeatureHighlights.releases {
            #expect((3...4).contains(highlights.count), "\(version)")
            #expect(Set(highlights.map(\.id)).count == highlights.count, "\(version)")
            for highlight in highlights {
                #expect(UIImage(systemName: highlight.systemImage) != nil, "\(highlight.systemImage)")
            }
        }
    }

    @Test("Updating from the last release without highlights to the redesign shows What's New")
    func redesignShowsWhatsNew() {
        let plan = FirstRunPlan(
            hasSeenOrigin: true,
            hasConnections: true,
            syncChoice: true,
            usageDataChoice: false,
            lastSeenVersion: "1.3.1",
            currentVersion: "1.4.0",
            hasHighlightsForCurrentVersion: FeatureHighlights.release("1.4.0") != nil
        )

        #expect(plan.presentation == .whatsNew(version: "1.4.0"))
    }
}
