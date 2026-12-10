//
//  FeatureTipsTests.swift
//  TableProTests
//

import Foundation
import Testing
import TipKit

@testable import TablePro

struct FeatureTipsPlanTests {
    private let support = URL(fileURLWithPath: "/tmp/tablepro-support", isDirectory: true)

    @Test("The unit test host never configures tips")
    func unitTestHost() {
        #expect(FeatureTipsPlan.resolve(
            isUnitTestHost: true,
            isIsolated: false,
            supportDirectory: support,
            requestedTipIds: nil
        ) == nil)
    }

    @available(macOS 14.0, *)
    @Test("A shipped launch shows every tip and keeps the store under the support directory")
    func production() throws {
        let plan = try #require(FeatureTipsPlan.resolve(
            isUnitTestHost: false,
            isIsolated: false,
            supportDirectory: support,
            requestedTipIds: "open-quickly"
        ))

        #expect(plan.visibility == .normal)
        #expect(plan.datastoreDirectory == support.appendingPathComponent("Tips", isDirectory: true))
        #expect(plan.allows(OpenQuicklyTip.tipId))
    }

    @available(macOS 14.0, *)
    @Test("A UI test sandbox hides every tip unless the test names one")
    func sandboxHidesTips() throws {
        let plan = try #require(FeatureTipsPlan.resolve(
            isUnitTestHost: false,
            isIsolated: true,
            supportDirectory: support,
            requestedTipIds: nil
        ))

        #expect(plan.visibility == .hideAll)
        #expect(!plan.allows(OpenQuicklyTip.tipId))
    }

    @available(macOS 14.0, *)
    @Test("A UI test sandbox shows only the tips the test names")
    func sandboxShowsNamedTips() throws {
        let plan = try #require(FeatureTipsPlan.resolve(
            isUnitTestHost: false,
            isIsolated: true,
            supportDirectory: support,
            requestedTipIds: " open-quickly , find-past-queries "
        ))

        #expect(plan.visibility == .showOnly([OpenQuicklyTip.tipId, FindPastQueriesTip.tipId]))
        #expect(plan.allows(FindPastQueriesTip.tipId))
        #expect(!plan.allows(KeepTableOpenTip.tipId))
    }
}

struct FeatureTipCatalogTests {
    @available(macOS 14.0, *)
    @Test("Tip ids are stored keys, so they never change")
    func pinnedIds() {
        #expect(FeatureTipCatalog.ids == ["keep-table-open", "open-quickly", "find-past-queries", "unsaved-edits"])
        #expect(Set(FeatureTipCatalog.ids).count == FeatureTipCatalog.ids.count)
    }

    @available(macOS 14.0, *)
    @Test("Named ids map to their tip types")
    func typesForIds() {
        let types = FeatureTipCatalog.types(for: [OpenQuicklyTip.tipId])

        #expect(types.count == 1)
        #expect(types.first == OpenQuicklyTip.self)
    }

    @available(macOS 14.0, *)
    @Test("The unsaved edits tip can be shown on its own under the sandbox")
    func unsavedEditsTipIsInTheCatalog() {
        let types = FeatureTipCatalog.types(for: [UnsavedEditsTip.tipId])

        #expect(types.count == 1)
        #expect(types.first == UnsavedEditsTip.self)
    }
}

struct FeatureTipCopyTests {
    @Test("A bound shortcut is named in the message")
    func withShortcut() {
        #expect(FeatureTipCopy.openQuicklyMessage(shortcut: "⇧⌘O").contains("⇧⌘O"))
        #expect(FeatureTipCopy.findPastQueriesMessage(shortcut: "⌘Y").contains("⌘Y"))
    }

    @Test("A cleared shortcut points at the menu item instead")
    func withoutShortcut() {
        #expect(FeatureTipCopy.openQuicklyMessage(shortcut: nil).contains("Navigate > Open Quickly…"))
        #expect(FeatureTipCopy.findPastQueriesMessage(shortcut: "").contains("Show Query History"))
    }
}

struct FeatureTipDonationTests {
    @available(macOS 14.0, *)
    @Test("An invalidated tip needs no donation")
    func invalidatedNeedsNone() {
        #expect(!FeatureTipDonation.isNeeded(status: .invalidated(.actionPerformed), donations: 0, enough: 10))
        #expect(!FeatureTipDonation.isNeeded(status: .invalidated(.displayCountExceeded), donations: 0, enough: nil))
    }

    @available(macOS 14.0, *)
    @Test("A pending tip with nine of ten donations needs one more")
    func nineOfTenNeedsOne() {
        #expect(FeatureTipDonation.isNeeded(status: .pending, donations: 9, enough: 10))
    }

    @available(macOS 14.0, *)
    @Test("Ten of ten donations need no more")
    func tenOfTenNeedsNone() {
        #expect(!FeatureTipDonation.isNeeded(status: .pending, donations: 10, enough: 10))
        #expect(!FeatureTipDonation.isNeeded(status: .available, donations: 12, enough: 10))
    }

    // Each tip shows at the first action it explains, so one donation meets its rule and a second writes nothing.
    @available(macOS 14.0, *)
    @Test("One donation is enough for every tip")
    func oneDonationMeetsEveryRule() {
        let counts = [
            KeepTableOpenTip.replacementsCounted,
            OpenQuicklyTip.opensCounted,
            FindPastQueriesTip.queryRunsCounted,
            UnsavedEditsTip.editsCounted,
        ]
        for enough in counts {
            #expect(FeatureTipDonation.isNeeded(status: .pending, donations: 0, enough: enough))
            #expect(!FeatureTipDonation.isNeeded(status: .available, donations: 1, enough: enough))
        }
    }

    @available(macOS 14.0, *)
    @Test("A tip whose rule has a window needs donations until it is invalidated")
    func windowedTipAlwaysNeeds() {
        #expect(FeatureTipDonation.isNeeded(status: .pending, donations: 500, enough: nil))
        #expect(FeatureTipDonation.isNeeded(status: .available, donations: 500, enough: nil))
    }
}
