import AppKit
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
private final class CountingToolbar: NSToolbar {
    private(set) var validationCount = 0

    override func validateVisibleItems() {
        validationCount += 1
    }
}

// A real NSToolbar, because what these pin is what AppKit does with the `isHidden` writes.
@MainActor
struct ToolbarHiddenSetTests {
    // The spaces and tracking separators need a window's split view to mean anything, so they are left out.
    private static let placed: [NSToolbarItem.Identifier] = [
        MainWindowToolbar.activity,
        MainWindowToolbar.newTab,
        MainWindowToolbar.addRow,
        MainWindowToolbar.viewSwitcher,
        MainWindowToolbar.saveChanges,
        MainWindowToolbar.stop,
        MainWindowToolbar.run,
    ]

    // Autosave off and a private identifier: the test host shares the app's defaults.
    private func makeOwner() -> (owner: MainWindowToolbar, toolbar: CountingToolbar) {
        let toolbar = CountingToolbar(identifier: "com.TablePro.tests.hidden.\(UUID().uuidString)")
        let owner = MainWindowToolbar(managedToolbar: toolbar)
        toolbar.autosavesConfiguration = false
        for (index, identifier) in Self.placed.enumerated() {
            toolbar.insertItem(withItemIdentifier: identifier, at: index)
        }
        return (owner, toolbar)
    }

    private func item(_ identifier: NSToolbarItem.Identifier, in toolbar: NSToolbar) -> NSToolbarItem? {
        toolbar.items.first { $0.itemIdentifier == identifier }
    }

    // A toolbar with no window announces an insert only once its items are next read, and the delegate hears it only
    // once the run loop turns, so the wait reads the items and turns it.
    private func settle(_ toolbar: CountingToolbar) async throws {
        try await waitUntil { toolbar.items.count >= Self.placed.count && toolbar.validationCount > 0 }
        await runLoopTurn()
    }

    // `RunLoop.main.perform` runs blocks in order, so this returns behind every observer callback queued before it.
    private func runLoopTurn() async {
        await withCheckedContinuation { continuation in
            RunLoop.main.perform { continuation.resume() }
        }
    }

    @available(macOS 15.0, *)
    @Test("Applying a context hides exactly its set and validates once")
    func applyWritesTheResolversSet() throws {
        let (owner, toolbar) = makeOwner()
        let context = ToolbarContext(tabKind: .serverDashboard)
        let visibility = ToolbarContextResolver.visibility(for: context.visibilityKey)
        #expect(visibility.hidden == [
            MainWindowToolbar.viewSwitcher, MainWindowToolbar.saveChanges, MainWindowToolbar.run, MainWindowToolbar.stop,
            MainWindowToolbar.filter, MainWindowToolbar.addRow,
        ])

        let baseline = toolbar.validationCount
        owner.apply(visibility)

        #expect(toolbar.validationCount == baseline + 1)
        #expect(owner.visibility == visibility)
        for identifier in Self.placed {
            let placedItem = try #require(item(identifier, in: toolbar))
            #expect(placedItem.isHidden == visibility.hides(identifier), "\(identifier.rawValue)")
        }
    }

    // Measured on macOS 27: 200 passes that hid the items around a palette item left it at its index, visible.
    @available(macOS 15.0, *)
    @Test("An item added from the palette keeps its place and stays visible through a pass")
    func paletteItemSurvivesAPass() throws {
        let (owner, toolbar) = makeOwner()
        toolbar.insertItem(withItemIdentifier: MainWindowToolbar.previewSQL, at: 3)
        let before = toolbar.items.map(\.itemIdentifier)

        owner.apply(ToolbarVisibility(hidden: [MainWindowToolbar.previewSQL, MainWindowToolbar.saveChanges]))

        let preview = try #require(item(MainWindowToolbar.previewSQL, in: toolbar))
        #expect(preview.isHidden == false)
        #expect(toolbar.items.map(\.itemIdentifier) == before)
        #expect(toolbar.items.firstIndex { $0.itemIdentifier == MainWindowToolbar.previewSQL } == 3)
        #expect(item(MainWindowToolbar.saveChanges, in: toolbar)?.isHidden == true)
    }

    // Never written, not merely written false: a pass has no business with an item the app did not place.
    @available(macOS 15.0, *)
    @Test("A pass leaves an item the user added untouched")
    func paletteItemIsNeverWritten() throws {
        let (owner, toolbar) = makeOwner()
        toolbar.insertItem(withItemIdentifier: MainWindowToolbar.results, at: 2)
        let results = try #require(item(MainWindowToolbar.results, in: toolbar))
        results.isHidden = true

        owner.apply(ToolbarVisibility())

        #expect(results.isHidden == true)
        #expect(item(MainWindowToolbar.activity, in: toolbar)?.isHidden == false)
    }

    // Measured on macOS 27: a cached instance dragged back in from the palette arrived still hidden and drew nothing.
    @Test("Every hideable item is built fresh on each vend")
    func hideableItemsAreNeverCached() {
        let owner = MainWindowToolbar()
        let owned = ToolbarContextResolver.hideableIdentifiers.filter { !$0.rawValue.hasPrefix("NSToolbar") }

        #expect(!owned.isEmpty)
        for identifier in owned {
            let vends = [true, false].map { flag in
                owner.toolbar(owner.managedToolbar, itemForItemIdentifier: identifier, willBeInsertedIntoToolbar: flag)
            }
            // Two nils are also "not the same instance".
            guard let first = vends[0], let second = vends[1] else {
                Issue.record("\(identifier.rawValue) vended nil: \(vends.map { $0 == nil })")
                continue
            }
            #expect(first !== second, "\(identifier.rawValue) handed back a cached instance")
        }
    }

    // A dropped item is not in `NSToolbar.items` until the announcement returns, so it shows for one turn.
    @available(macOS 15.0, *)
    @Test("An item put back from the palette takes the context on the next turn")
    func droppedItemTakesTheContextNextTurn() async throws {
        let (owner, toolbar) = makeOwner()
        try await settle(toolbar)
        owner.apply(ToolbarVisibility(hidden: [MainWindowToolbar.run]))
        let index = try #require(toolbar.items.firstIndex { $0.itemIdentifier == MainWindowToolbar.run })
        toolbar.removeItem(at: index)

        toolbar.insertItem(withItemIdentifier: MainWindowToolbar.run, at: index)
        let dropped = try #require(item(MainWindowToolbar.run, in: toolbar))
        #expect(dropped.isHidden == false, "A fresh item arrives visible, and the pass is not run in the notification")

        try await waitUntil { dropped.isHidden }
    }

    // Each announced drop asks for a pass; they coalesce. The count is read again a turn after the first pass, so a
    // second one queued behind it would still count. Every wait reads `NSToolbar.items`, standing in for a window's layout.
    @available(macOS 15.0, *)
    @Test("Two items put back in one turn cost exactly one pass")
    func aBurstOfDropsIsOnePass() async throws {
        let (owner, toolbar) = makeOwner()
        try await settle(toolbar)
        owner.apply(ToolbarVisibility(hidden: [MainWindowToolbar.run, MainWindowToolbar.saveChanges]))
        for identifier in [MainWindowToolbar.saveChanges, MainWindowToolbar.run] {
            let index = try #require(toolbar.items.firstIndex { $0.itemIdentifier == identifier })
            toolbar.removeItem(at: index)
        }
        _ = toolbar.items
        await runLoopTurn()

        let beforeDrops = toolbar.validationCount
        toolbar.insertItem(withItemIdentifier: MainWindowToolbar.run, at: 2)
        toolbar.insertItem(withItemIdentifier: MainWindowToolbar.saveChanges, at: 3)
        let afterDrops = toolbar.validationCount
        #expect(afterDrops == beforeDrops, "The pass must not run inside the announcement")

        try await waitUntil { toolbar.items.count == Self.placed.count && toolbar.validationCount > afterDrops }
        _ = toolbar.items
        await runLoopTurn()
        #expect(toolbar.validationCount == afterDrops + 1)
        #expect(item(MainWindowToolbar.run, in: toolbar)?.isHidden == true)
        #expect(item(MainWindowToolbar.saveChanges, in: toolbar)?.isHidden == true)
    }

    // MARK: - The commit verb on a live item

    // A Create Table draft raises and drops its change as the user types; a label that followed it reflowed the titlebar.
    @Test("Staging a change under a live commit control leaves its label alone")
    func stagingLeavesTheLabelAlone() async throws {
        let (owner, toolbar) = makeOwner()
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(database: "db_a"))
        fixture.tabManager.addTab()
        owner.repoint(to: fixture.coordinator)
        try await settle(toolbar)
        let commit = try #require(item(MainWindowToolbar.saveChanges, in: toolbar))
        #expect(commit.label == String(localized: "Save Changes"))

        for staged in [PendingChangeKind.createTable, .principals, nil] {
            let before = toolbar.validationCount
            fixture.coordinator.toolbarState.pendingChange = staged
            await runLoopTurn()
            #expect(
                toolbar.validationCount > before,
                "The toolbar-state observer never ran, so the label check below proves nothing"
            )
            #expect(commit.label == String(localized: "Save Changes"), "\(String(describing: staged))")
            #expect(commit.menuFormRepresentation?.title == String(localized: "Save Changes"))
        }
    }

    @available(macOS 15.0, *)
    @Test("The live commit control shows while a change is staged and leaves once it is saved")
    func commitControlFollowsTheStagedChange() async throws {
        let (owner, toolbar) = makeOwner()
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(database: "db_a"))
        fixture.tabManager.addTab()
        owner.repoint(to: fixture.coordinator)
        try await settle(toolbar)
        let commit = try #require(item(MainWindowToolbar.saveChanges, in: toolbar))
        try await waitUntil { commit.isHidden }

        fixture.coordinator.toolbarState.pendingChange = .file
        try await waitUntil { !commit.isHidden }
        #expect(owner.visibility.hides(MainWindowToolbar.saveChanges) == false)

        fixture.coordinator.toolbarState.pendingChange = nil
        try await waitUntil { commit.isHidden }
    }

    @Test("Switching to another kind of tab relabels the live commit control")
    func tabSwitchRelabelsTheCommitControl() async throws {
        let (owner, toolbar) = makeOwner()
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(database: "db_a"))
        fixture.tabManager.addTab()
        owner.repoint(to: fixture.coordinator)
        let commit = try #require(item(MainWindowToolbar.saveChanges, in: toolbar))
        #expect(commit.label == String(localized: "Save Changes"))

        fixture.tabManager.addCreateTableTab()
        try await waitUntil { commit.label == String(localized: "Create Table") }
        #expect(commit.menuFormRepresentation?.title == String(localized: "Create Table"))

        fixture.tabManager.selectTab(at: 0)
        try await waitUntil { commit.label == String(localized: "Save Changes") }
    }
}
