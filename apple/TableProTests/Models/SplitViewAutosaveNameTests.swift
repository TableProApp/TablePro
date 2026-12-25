//
//  SplitViewAutosaveNameTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProUtilities
import Testing

struct SplitViewAutosaveNameTests {
    @Test("Production keeps the bare name a user's saved widths hang off")
    func productionKeepsTheBareName() {
        #expect(
            SplitViewAutosaveName.autosaveName(SplitViewAutosaveName.base, isUnitTestHost: false, isIsolated: false)
                == "com.TablePro.mainSplit"
        )
    }

    @Test("A sandboxed run names no record, so nothing reaches the real defaults domain")
    func sandboxNamesNoRecord() {
        #expect(SplitViewAutosaveName.autosaveName("MainEditorWindow", isUnitTestHost: false, isIsolated: true) == nil)
        #expect(SplitViewAutosaveName.autosaveName("MainEditorWindow", isUnitTestHost: true, isIsolated: true) == nil)
    }

    @Test("A toolbar autosaves only in production, the same rule as an autosave name")
    func toolbarAutosaveFollowsTheNameRule() {
        #expect(SplitViewAutosaveName.allowsAutosave(isUnitTestHost: false, isIsolated: false))
        #expect(!SplitViewAutosaveName.allowsAutosave(isUnitTestHost: false, isIsolated: true))
        #expect(!SplitViewAutosaveName.allowsAutosave(isUnitTestHost: true, isIsolated: false))
        #expect(!SplitViewAutosaveName.allowsAutosave(isUnitTestHost: true, isIsolated: true))
    }

    @Test("No toolbar the unit test host builds autosaves its arrangement")
    @MainActor
    func unitTestHostToolbarsDoNotAutosave() {
        #expect(!SplitViewAutosaveName.allowsAutosave)
        #expect(!MainWindowToolbar().managedToolbar.autosavesConfiguration)
        #expect(!CompareSyncWindowController.makeToolbar(delegate: nil).autosavesConfiguration)
    }

    @Test("The unit test host names no autosave record, so no window it builds writes one")
    @MainActor
    func unitTestHostNamesNoRecord() {
        #expect(SplitViewAutosaveName.current(SplitViewAutosaveName.base) == nil)
        #expect(SplitViewAutosaveName.current(SplitViewAutosaveName.historyDrawer(connectionId: UUID())) == nil)
    }

    @Test("The saved height is the bottom pane's, and a pane that never opened has none")
    func savedBottomHeightReadsTheLastPane() throws {
        let suite = "SplitViewAutosaveNameTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let key = SplitViewAutosaveKey.key(forAutosaveName: "Split")
        let top = "0.000000, 0.000000, 800.000000, 350.000000, NO, NO"
        func height() -> CGFloat? { SplitViewAutosaveName.savedBottomHeight("Split", defaults: defaults) }

        #expect(height() == nil)
        defaults.set([top, "0.000000, 0.000000, 0.000000, 0.000000, YES, NO"], forKey: key)
        #expect(height() == nil)
        defaults.set([top, "0.000000, 351.000000, 800.000000, 299.000000, YES, NO"], forKey: key)
        #expect(height() == 299)
        defaults.set(["something else"], forKey: key)
        #expect(height() == nil)
    }
}
