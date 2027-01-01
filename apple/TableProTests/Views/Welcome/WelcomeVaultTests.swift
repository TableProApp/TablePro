//
//  WelcomeVaultTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProFFI
import Testing

@MainActor
struct WelcomeVaultTests {
    private static let everyone = TeamLibraryVault(id: "t1", teamID: "t1", name: "Everyone", title: "Everyone", canWrite: true)
    private static let production = TeamLibraryVault(id: "v1", teamID: "t1", name: "Production", title: "Production", canWrite: false)

    @Test("Without a second vault the list has no vault header and nothing to pick")
    func oneVault() throws {
        let fixture = try WelcomeLibraryFixture()
        fixture.viewModel.showTeamLibrary([], vaults: [])

        #expect(fixture.viewModel.outline.sections.map(\.kind) == [.connections])
        #expect(!fixture.viewModel.showsSectionHeaders)
    }

    @Test("Each vault gets a header after the person's own connections, the sync status on the first alone")
    func headers() throws {
        let fixture = try WelcomeLibraryFixture()
        fixture.viewModel.showTeamLibrary([], vaults: [Self.everyone, Self.production])

        #expect(fixture.viewModel.outline.sections.map(\.kind) == [.connections, .vault("t1"), .vault("v1")])
        #expect(fixture.viewModel.rowModel(for: .section(.vault("t1")))
            == .vaultSection(id: "t1", title: "Everyone", isEmpty: true, showsStatus: true))
        #expect(fixture.viewModel.rowModel(for: .section(.vault("v1")))
            == .vaultSection(id: "v1", title: "Production", isEmpty: true, showsStatus: false))
    }

    @Test("Picking a vault shows only it, until All Connections or a project is picked, the one in force included")
    func picksAVault() throws {
        let fixture = try WelcomeLibraryFixture()
        let model = fixture.viewModel
        model.setUp()
        model.showTeamLibrary([], vaults: [Self.everyone, Self.production])
        model.selectVault("v1")

        #expect(model.outline.sections.map(\.kind) == [.vault("v1")])
        #expect(model.listState == .emptyVault("Production", canWrite: false))

        // Already on All Connections, as File > Project would pick it again.
        fixture.scope.setActiveProject(nil)
        #expect(model.activeVaultID == nil)
        #expect(model.outline.sections.map(\.kind) == [.connections, .vault("t1"), .vault("v1")])
    }

    @Test("A vault that goes takes its pick with it")
    func vaultGoes() throws {
        let fixture = try WelcomeLibraryFixture()
        fixture.viewModel.showTeamLibrary([], vaults: [Self.everyone, Self.production])
        fixture.viewModel.selectVault("v1")
        fixture.viewModel.showTeamLibrary([], vaults: [])

        #expect(fixture.viewModel.activeVaultID == nil)
        #expect(fixture.viewModel.outline.sections.map(\.kind) == [.connections])
    }

    @Test("A vault's header opens its settings, and New Vault shows only where one can be made")
    func menu() {
        func context(_ rows: [LibraryRowID], canMake: Bool) -> WelcomeMenuContext {
            var context = WelcomeMenuSpecTests().context(rows: rows)
            context.vaults = [Self.everyone, Self.production]
            context.canMakeVault = canMake
            return context
        }
        let header: [LibraryRowID] = [.section(.vault("v1"))]
        #expect(WelcomeMenuSpec.sections(for: context(header, canMake: false)) == [
            WelcomeMenuSection([.command("Vault Settings…", .vaultSettings("v1"))]),
        ])
        #expect(WelcomeMenuSpec.sections(for: context(header, canMake: true)) == [
            WelcomeMenuSection([.command("Vault Settings…", .vaultSettings("v1")), .command("New Vault…", .newVault(teamID: "t1"))]),
        ])
        let new = WelcomeMenuItem.command("New Vault…", .newVault(teamID: nil))
        #expect(WelcomeMenuSpec.sections(for: context([], canMake: true)).first?.items.contains(new) == true)
        #expect(WelcomeMenuSpec.sections(for: context([], canMake: false)).first?.items.contains(new) == false)
    }

    @Test("The question before a publish names the vault once there are several, and the team as before when not")
    func publishQuestion() {
        let connection = DatabaseConnection(name: "Orders", type: .postgresql)
        #expect(WelcomeViewModel.teamLibraryPublishConfirmationTitle(for: [connection], vault: "Production")
            == "Publish “Orders” to “Production”?")
        #expect(WelcomeViewModel.teamLibraryPublishConfirmationTitle(for: [connection]) == "Publish “Orders” to Your Team?")
        #expect(WelcomeViewModel.teamLibraryPublishConfirmationMessage(syncsPasswords: true, vault: "Production")
            .hasPrefix("Everyone in “Production”"))
    }
}

@MainActor
struct TeamLibraryTreeVaultTests {
    private func query(_ id: String, team: String) -> TeamLibraryQuery {
        TeamLibraryQuery(
            id: id, name: id, query: "select 1", keyword: nil, folderName: nil, lastWriter: nil, teamID: team, canWrite: true
        )
    }

    private func titles(hasVaults: Bool, open: String? = nil, _ queries: [TeamLibraryQuery]) -> [String] {
        let names = ["a": "Archive", "e": "Everyone", "p": "Production"]
        return TeamLibraryTree.sections(TeamLibraryTree.Input(
            content: TeamLibraryContent(connections: [], queries: queries),
            hasVaults: hasVaults,
            openVaultID: open,
            teamName: { names[$0] }
        )).map(\.title)
    }

    @Test("The vault of the window's connection comes first, the others by name")
    func openVaultFirst() {
        let queries = [query("1", team: "a"), query("2", team: "e"), query("3", team: "p")]
        #expect(titles(hasVaults: true, open: "p", queries) == ["Production", "Archive", "Everyone"])
        #expect(titles(hasVaults: true, queries) == ["Archive", "Everyone", "Production"])
    }

    @Test("The only section is Team Library in a team with one vault, and the vault's own name with several")
    func onlySection() {
        #expect(titles(hasVaults: false, [query("1", team: "e")]) == ["Team Library"])
        #expect(titles(hasVaults: true, [query("1", team: "p")]) == ["Production"])
    }
}
