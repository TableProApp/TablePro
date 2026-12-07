//
//  SharingMenuGroupTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct SharingMenuGroupTests {
    private func fileMenu() throws -> NSMenu {
        try #require(FileMenuBuilder.build(keyboard: KeyboardSettings()).submenu)
    }

    private func share(in menu: NSMenu) throws -> NSMenuItem {
        try #require(menu.items.first { $0.identifier == SharingMenuGroup.identifier })
    }

    private func separator(in menu: NSMenu) throws -> NSMenuItem {
        try #require(menu.items.first { $0.identifier == SharingMenuGroup.separatorIdentifier })
    }

    private func linkItems(in share: NSMenuItem) -> [NSMenuItem] {
        (share.submenu?.items ?? []).filter { $0.action.map(SharingMenuGroup.linkActions.contains) == true }
    }

    private func item(_ identifier: NSUserInterfaceItemIdentifier, in share: NSMenuItem) throws -> NSMenuItem {
        try #require(share.submenu?.items.first { $0.identifier == identifier })
    }

    @Test("File > Share holds the three link commands, then the team publish submenu behind its own separator")
    func shareSubmenuLayout() throws {
        let share = try share(in: try fileMenu())
        let items = try #require(share.submenu?.items)

        #expect(share.title == String(localized: "Share"))
        #expect(linkItems(in: share).count == 3)
        #expect(items.dropLast().last?.identifier == SharingMenuGroup.teamSeparatorIdentifier)
        #expect(items.last?.identifier == TeamPublishMenuGroup.identifier)
    }

    @Test("With neither share links nor a writable team, Share and its separator hide; other File items keep their state")
    func hidesWithNothingToShare() throws {
        let menu = try fileMenu()
        let share = try share(in: menu)
        let separator = try separator(in: menu)
        let others = menu.items.filter { $0 !== share && $0 !== separator }
        let othersHidden = others.map(\.isHidden)

        SharingMenuGroup.apply(links: false, team: false, in: menu)
        #expect(share.isHidden)
        #expect(separator.isHidden)
        #expect(others.map(\.isHidden) == othersHidden)

        SharingMenuGroup.apply(links: true, team: false, in: menu)
        #expect(!share.isHidden)
        #expect(!separator.isHidden)
    }

    @Test("Inside Share, links and team publishing each show only when available, split only when both show")
    func linksAndTeamShowIndependently() throws {
        let menu = try fileMenu()
        let share = try share(in: menu)
        let teamSeparator = try item(SharingMenuGroup.teamSeparatorIdentifier, in: share)
        let publish = try item(TeamPublishMenuGroup.identifier, in: share)

        SharingMenuGroup.apply(links: true, team: false, in: menu)
        #expect(linkItems(in: share).allSatisfy { !$0.isHidden })
        #expect(teamSeparator.isHidden)
        #expect(publish.isHidden)

        SharingMenuGroup.apply(links: false, team: true, in: menu)
        #expect(linkItems(in: share).allSatisfy { $0.isHidden })
        #expect(teamSeparator.isHidden)
        #expect(!publish.isHidden)

        SharingMenuGroup.apply(links: true, team: true, in: menu)
        #expect(linkItems(in: share).allSatisfy { !$0.isHidden })
        #expect(!teamSeparator.isHidden)
        #expect(!publish.isHidden)
    }

    @Test("Sharing follows the server: tablepro.app shares, a company server does not")
    func availabilityFollowsTheServer() {
        #expect(ShareAvailability.isAvailable(in: AccountState()))
        #expect(!ShareAvailability.isAvailable(in: AccountState(server: AccountSettingsContentTests.companyServer)))
    }
}
