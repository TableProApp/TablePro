// MySQL tells accounts apart by name and host, so New User refuses a name only where the host is taken too.

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
struct PrincipalCreateDraftTests {
    private let hosted = UsersRolesViewModel.Capabilities(hostScoping: true)

    private func makeManager() -> PrincipalChangeManager {
        let manager = PrincipalChangeManager()
        manager.load(
            principals: [
                PluginPrincipalInfo(ref: PluginPrincipalRef(name: "app", host: "10.0.0.1")),
                PluginPrincipalInfo(ref: PluginPrincipalRef(name: "app", host: "localhost"))
            ],
            catalog: PluginPrivilegeCatalog()
        )
        return manager
    }

    @Test("A name held for one host is free for another")
    func sameNameOtherHost() {
        let manager = makeManager()
        let draft = PrincipalCreateDraft(name: "app", password: "p")
        let definition = draft.definition(for: hosted)
        #expect(definition.ref == PluginPrincipalRef(name: "app", host: "%"))
        #expect(!manager.isListedOrStaged(definition.ref))

        manager.stageCreate(definition)

        #expect(manager.pendingCreates.map(\.ref) == [definition.ref])
        #expect(manager.isListedOrStaged(definition.ref))
    }

    @Test("The same name and host is taken however the host is typed", arguments: ["10.0.0.1", " 10.0.0.1 ", "LOCALHOST"])
    func sameNameSameHost(_ host: String) {
        let draft = PrincipalCreateDraft(name: " app ", host: host, password: "p")
        #expect(makeManager().isListedOrStaged(draft.definition(for: hosted).ref))
    }

    @Test("An empty host is any host, as its prompt says")
    func emptyHost() {
        #expect(PrincipalCreateDraft(name: "app", host: " ").definition(for: hosted).ref.host == "%")
    }

    @Test("Where accounts have no host, the name alone is compared and none is sent")
    func namesOnly() {
        let manager = PrincipalChangeManager()
        manager.load(principals: [PluginPrincipalInfo(ref: PluginPrincipalRef(name: "app"))], catalog: PluginPrivilegeCatalog())
        let ref = PrincipalCreateDraft(name: "app").definition(for: UsersRolesViewModel.Capabilities()).ref
        #expect(ref.host == nil)
        #expect(manager.isListedOrStaged(ref))
    }

    @Test("A user needs a password, and a role does not take one")
    func passwords() {
        let capabilities = UsersRolesViewModel.Capabilities(roleMembership: true)
        #expect(!PrincipalCreateDraft(name: "app").isComplete(for: capabilities))
        #expect(PrincipalCreateDraft(name: "app", password: "p").isComplete(for: capabilities))
        let role = PrincipalCreateDraft(name: "app", password: "p", isRole: true)
        #expect(role.isComplete(for: capabilities))
        #expect(role.definition(for: capabilities).password == nil)
        #expect(!PrincipalCreateDraft(name: " ", password: "p").isComplete(for: capabilities))
    }

    @Test("Typesense makes the key itself, so its form asks for no password")
    func typesenseTakesNoPassword() {
        let type = DatabaseType(rawValue: "Typesense")
        #expect(!PluginManager.shared.supportsPrincipalPassword(for: type))
        #expect(!PluginManager.shared.supportsPrincipalConnectionLimit(for: type))
        #expect(PluginManager.shared.supportsPrincipalPassword(for: .mysql))
        #expect(PrincipalCreateDraft(name: "search").isComplete(for: UsersRolesViewModel.Capabilities(password: false)))
    }

    @Test("Only a change to the connected account's own host warns about it")
    func selfImpactComparesHosts() {
        let manager = makeManager()
        manager.stageDrop(PluginPrincipalRef(name: "app", host: "10.0.0.1"), options: PluginPrincipalDropOptions())

        #expect(manager.selfImpact(connected: PluginPrincipalRef(name: "app", host: "localhost")) == nil)
        let warning = manager.selfImpact(connected: PluginPrincipalRef(name: "app", host: "10.0.0.1"))
        #expect(warning?.contains("app@10.0.0.1") == true)
    }
}
