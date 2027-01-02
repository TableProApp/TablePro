//
//  VaultMenuTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct VaultMenuTests {
    private func vaults(_ list: [VaultInfo], canMake: Bool) async throws -> TeamVaults {
        let fixture = try await TeamLibraryFixture()
        let service = FakeTeamVaultsService()
        service.update { $0.lists = [TeamLibraryFixture.team: TeamVaultFixtures.list(list, canMake: canMake)] }
        let vaults = TeamVaults(service: service)
        vaults.start(following: fixture.library)
        try await fixture.start()
        try await waitUntil { vaults.lists[TeamLibraryFixture.team] != nil }
        return vaults
    }

    private func titles(_ vaults: TeamVaults) -> [String] {
        let menu = NSMenu()
        VaultMenuDelegate(vaults: { vaults }).menuNeedsUpdate(menu)
        return menu.items.filter { !$0.isSeparatorItem }.map(\.title)
    }

    @Test("File > Vault is there and hidden until a team offers vaults")
    func hiddenWhileDark() async throws {
        let file = try #require(FileMenuBuilder.build(keyboard: KeyboardSettings()).submenu)
        let item = try #require(file.items.first { $0.identifier == VaultMenuGroup.identifier })
        #expect(item.isHidden)

        let one = try await vaults([TeamVaultFixtures.first()], canMake: false)
        #expect(!VaultMenuGroup.isAvailable(one))
        let maker = try await vaults([TeamVaultFixtures.first()], canMake: true)
        #expect(VaultMenuGroup.isAvailable(maker))

        VaultMenuGroup.apply(isShown: true, in: file)
        #expect(!item.isHidden)
        VaultMenuGroup.apply(isShown: false, in: file)
        #expect(item.isHidden)
    }

    @Test("File > Show History is there and hidden until a vault may keep versions")
    func historyHiddenWhileDark() throws {
        let file = try #require(FileMenuBuilder.build(keyboard: KeyboardSettings()).submenu)
        let item = try #require(file.items.first { $0.identifier == ItemHistoryMenuGroup.identifier })
        #expect(item.isHidden)

        ItemHistoryMenuGroup.apply(isShown: true, in: file)
        #expect(!item.isHidden)
    }

    @Test("It lists each vault's settings, and New Vault can't be picked where none can be made")
    func lists() async throws {
        let two = try await vaults([TeamVaultFixtures.first(), TeamVaultFixtures.production()], canMake: false)
        #expect(titles(two) == ["New Vault…", "Vault Settings", "Everyone…", "Production…"])

        let menu = NSMenu()
        VaultMenuDelegate(vaults: { two }).menuNeedsUpdate(menu)
        #expect(menu.items.first?.action == nil)
        #expect(menu.items.last?.representedObject as? VaultMenuTarget
            == VaultMenuTarget(id: TeamVaultFixtures.vault, name: "Production", teamID: TeamLibraryFixture.team))
    }

    @Test("Edit Together is there once a vault offers it, and dims where the tab is no query of one")
    func editTogether() async throws {
        let vaults = try await vaults([TeamVaultFixtures.first()], canMake: true)
        let menu = NSMenu()
        VaultMenuDelegate(vaults: { vaults }, offersEditTogether: { true }).menuNeedsUpdate(menu)
        let item = try #require(menu.items.first { $0.title == "Edit Together" })
        #expect(item.action == #selector(MainSplitViewController.toggleEditTogether(_:)))
        var context = MenuValidationContext()
        #expect(!MainSplitViewController.isEnabled(#selector(MainSplitViewController.toggleEditTogether(_:)), context: context))
        context.canEditTogether = true
        #expect(MainSplitViewController.isEnabled(#selector(MainSplitViewController.toggleEditTogether(_:)), context: context))
    }

    @Test("Everyone who edits the query too has their cursor in the menu, so the bar isn't the only way to it")
    func cursors() async throws {
        let vaults = try await vaults([TeamVaultFixtures.first()], canMake: true)
        let ana = LiveCursorTarget(person: FakeLiveEditing.person("ana"), name: "Ana")
        let bo = LiveCursorTarget(person: FakeLiveEditing.person("bo", session: "s2", at: nil), name: "Bo")
        let menu = NSMenu()
        VaultMenuDelegate(vaults: { vaults }, offersEditTogether: { true }, cursors: { [ana, bo] }).menuNeedsUpdate(menu)
        #expect(menu.items.prefix(4).map(\.title) == ["New Vault…", "Edit Together", "Go to Cursor of Ana", "Go to Cursor of Bo"])
        let action = #selector(MainSplitViewController.goToLiveCursor(_:))
        #expect(menu.items[2].action == action)
        #expect(menu.items[2].representedObject as? LiveCursorTarget == ana)
        var context = MenuValidationContext()
        #expect(!MainSplitViewController.isEnabled(action, context: context))
        context.canGoToLiveCursor = true
        #expect(MainSplitViewController.isEnabled(action, context: context))
    }

    @Test("A team at its limit says so, and one that can make another doesn't")
    func limit() {
        let twenty = (0..<20).map { _ in TeamVaultFixtures.production() }
        #expect(TeamVaultsSection.reachedLimit(of: TeamVaultFixtures.list(twenty, canMake: false)) == 20)
        #expect(TeamVaultsSection.reachedLimit(of: TeamVaultFixtures.list(twenty, canMake: true)) == nil)
        #expect(TeamVaultsSection.reachedLimit(of: TeamVaultFixtures.list([TeamVaultFixtures.first()], canMake: false)) == nil)
        #expect(TeamVaultsSection.detail(of: TeamVaultFixtures.production(role: nil)) == "You're not in it, 2 people")
    }
}
