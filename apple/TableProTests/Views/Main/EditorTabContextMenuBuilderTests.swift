//
//  EditorTabContextMenuBuilderTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct EditorTabContextMenuBuilderTests {
    private static let moveTitle = String(localized: "Move Tab to Connection…")
    private static let newWindowTitle = String(localized: "Move Tab to New Window")

    private func commands(
        offers: Bool,
        can: Bool,
        recorder: EditorTabCommandRecorder = EditorTabCommandRecorder(),
        pinned: Bool = false,
        canCloseOthers: Bool = true,
        canCloseAll: Bool = true
    ) -> EditorTabCommands {
        .stub(
            recorder: recorder,
            isPinned: pinned,
            canCloseOthers: canCloseOthers,
            canCloseAll: canCloseAll,
            offersMoveToConnection: offers,
            canMoveToConnection: can
        )
    }

    @Test("Move Tab to New Window from the menu names no drop point")
    func menuTearOffHasNoDropPoint() throws {
        let tabId = UUID()
        let recorder = EditorTabCommandRecorder()
        let menu = EditorTabContextMenuBuilder.menu(for: tabId, commands: commands(offers: false, can: false, recorder: recorder))
        let item = try #require(menu.items.first { $0.title == Self.newWindowTitle })

        (item.target as? ClosureMenuTarget)?.fire()

        #expect(recorder.tornOff.count == 1)
        #expect(recorder.tornOff.first?.0 == tabId)
        #expect(recorder.tornOff.first?.1 == nil)
    }

    @Test("A movable query tab offers Move Tab to Connection right after Move Tab to New Window")
    func queryTabOffersTheMove() throws {
        let tabId = UUID()
        let recorder = EditorTabCommandRecorder()
        let menu = EditorTabContextMenuBuilder.menu(for: tabId, commands: commands(offers: true, can: true, recorder: recorder))
        let titles = menu.items.map(\.title)

        let newWindow = try #require(titles.firstIndex(of: Self.newWindowTitle))
        let move = try #require(titles.firstIndex(of: Self.moveTitle))
        #expect(move == newWindow + 1)

        let item = menu.items[move]
        #expect(item.isEnabled)
        (item.target as? ClosureMenuTarget)?.fire()
        #expect(recorder.movedToConnection == [tabId])
    }

    @Test("A query tab that cannot move now leaves the item out (HIG Context menus: hide, don't dim)")
    func busyQueryTabHidesTheMove() {
        let menu = EditorTabContextMenuBuilder.menu(for: UUID(), commands: commands(offers: true, can: false))

        #expect(!menu.items.contains { $0.title == Self.moveTitle })
    }

    @Test("A tab that is not a query tab does not show the item")
    func otherTabsHideTheMove() {
        let menu = EditorTabContextMenuBuilder.menu(for: UUID(), commands: commands(offers: false, can: true))
        let titles = menu.items.map(\.title)

        #expect(!titles.contains(Self.moveTitle))
        #expect(titles.contains(Self.newWindowTitle))
    }

    @Test("A tab Keep Tab Open does not apply to opens on Pin Tab, and choosing it pins that tab")
    func unpinnedTabOffersPin() throws {
        let tabId = UUID()
        let recorder = EditorTabCommandRecorder()
        let menu = EditorTabContextMenuBuilder.menu(
            for: tabId,
            commands: commands(offers: false, can: false, recorder: recorder)
        )
        let titles = menu.items.map(\.title)

        #expect(!titles.contains(String(localized: "Keep Tab Open")))
        #expect(titles.first == String(localized: "Pin Tab"))
        #expect(!titles.contains(String(localized: "Unpin Tab")))

        (menu.items[0].target as? ClosureMenuTarget)?.fire()
        #expect(recorder.pinned.count == 1)
        #expect(recorder.pinned.first?.0 == tabId)
        #expect(recorder.pinned.first?.1 == true)
    }

    @Test("A pinned tab offers Unpin Tab, and choosing it unpins")
    func pinnedTabOffersUnpin() throws {
        let recorder = EditorTabCommandRecorder()
        let menu = EditorTabContextMenuBuilder.menu(
            for: UUID(),
            commands: commands(offers: false, can: false, recorder: recorder, pinned: true)
        )
        let item = try #require(menu.items.first { $0.title == String(localized: "Unpin Tab") })

        (item.target as? ClosureMenuTarget)?.fire()
        #expect(recorder.pinned.first?.1 == false)
    }

    @Test("A tab that can take a name offers Rename Tab right after Pin Tab, and choosing it edits that tab")
    func renamableTabOffersRename() throws {
        let tabId = UUID()
        let recorder = EditorTabCommandRecorder()
        let menu = EditorTabContextMenuBuilder.menu(for: tabId, commands: .stub(recorder: recorder, canRename: true))
        let titles = menu.items.map(\.title)

        let pin = try #require(titles.firstIndex(of: String(localized: "Pin Tab")))
        let rename = menu.items[pin + 1]
        #expect(rename.title == String(localized: "Rename Tab"))
        #expect(rename.isEnabled)
        #expect(!rename.title.hasSuffix("…"))

        (rename.target as? ClosureMenuTarget)?.fire()
        #expect(recorder.renameRequests == [tabId])
    }

    @Test("A tab that cannot take a name does not show Rename Tab")
    func otherTabsHideRename() {
        let menu = EditorTabContextMenuBuilder.menu(for: UUID(), commands: .stub(canRename: false))
        let titles = menu.items.map(\.title)

        #expect(!titles.contains(String(localized: "Rename Tab")))
        #expect(titles.contains(String(localized: "Pin Tab")))
    }

    @Test("Close Other Tabs and Close All Tabs are left out when they would close nothing")
    func idleBulkClosesHide() {
        let menu = EditorTabContextMenuBuilder.menu(
            for: UUID(),
            commands: commands(offers: false, can: false, canCloseOthers: false, canCloseAll: false)
        )
        let titles = menu.items.map(\.title)

        #expect(!titles.contains(String(localized: "Close Other Tabs")))
        #expect(!titles.contains(String(localized: "Close All Tabs")))
        #expect(titles.contains(String(localized: "Close Tab")))
    }

    @Test("The menu runs three groups and every item it shows works")
    func threeGroupsOfWorkingItems() {
        let menu = EditorTabContextMenuBuilder.menu(for: UUID(), commands: .stub(canRename: true))

        #expect(menu.items.filter { $0.isSeparatorItem }.count == 2)
        #expect(menu.items.allSatisfy { $0.isSeparatorItem || $0.isEnabled })
    }
}
