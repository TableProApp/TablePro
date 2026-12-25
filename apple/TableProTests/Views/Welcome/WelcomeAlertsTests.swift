import Foundation
@testable import TablePro
import TableProUIModels
import Testing

// Each question names what it acts on, says only the consequence below, and keeps its plain verb on Return.
@MainActor
struct WelcomeAlertsTests {
    private func viewModel(_ fixture: WelcomeLibraryFixture, deleting names: [String]) -> WelcomeViewModel {
        fixture.viewModel.connectionsToDelete = names.map { DatabaseConnection(name: $0, type: .mysql) }
        return fixture.viewModel
    }

    @Test("Deleting one connection names it, and says only what is lost")
    func deleteOne() throws {
        let fixture = try WelcomeLibraryFixture()
        let content = try #require(WelcomeAlerts.deleteConnections(viewModel(fixture, deleting: ["Billing"])).content)
        #expect(content.title == "Delete “Billing”?")
        #expect(content.message == "Its query history on this Mac is deleted too. This can’t be undone.")
        #expect(content.kind == .command("Delete"))
    }

    @Test("Deleting several counts them, and the saved queries that go too are named")
    func deleteSeveral() throws {
        let fixture = try WelcomeLibraryFixture()
        let viewModel = viewModel(fixture, deleting: ["Billing", "Orders", "Users"])
        viewModel.pendingDeleteHasFavorites = true
        let content = try #require(WelcomeAlerts.deleteConnections(viewModel).content)
        #expect(content.title == "Delete 3 Connections?")
        #expect(
            content.message
                == "Their query history on this Mac and the saved queries linked to them are deleted too. This can’t be undone."
        )
    }

    @Test("Deleting a group says its connections stay, and its subgroups do not")
    func deleteGroup() throws {
        let fixture = try WelcomeLibraryFixture()
        let viewModel = fixture.viewModel
        try viewModel.createGroup(name: "Production", color: .red, iconName: nil, parentId: nil, moving: [])
        let group = try #require(viewModel.groups.first { $0.name == "Production" })

        let plain = try #require(WelcomeAlerts.deleteGroup(group, viewModel).content)
        #expect(plain.title == "Delete “Production”?")
        #expect(plain.message == "Its connections move to the top level.")
        #expect(plain.kind == .command("Delete"))

        try viewModel.createGroup(name: "Europe", color: .red, iconName: nil, parentId: group.id, moving: [])
        let nested = try #require(WelcomeAlerts.deleteGroup(group, viewModel).content)
        #expect(nested.message == "Its subgroups are deleted too, and all their connections move to the top level.")
    }

    @Test("Excluding from sync names the connection and the sync it leaves")
    func excludeFromSync() throws {
        let fixture = try WelcomeLibraryFixture()
        let viewModel = fixture.viewModel
        viewModel.connectionsToExcludeFromSync = [DatabaseConnection(name: "Billing", type: .mysql)]
        viewModel.excludeFromSyncProvider = .iCloud
        let iCloud = try #require(WelcomeAlerts.excludeFromSync(viewModel).content)
        #expect(iCloud.title == "Exclude “Billing” from iCloud Sync?")
        #expect(iCloud.kind == .command("Exclude"))

        viewModel.connectionsToExcludeFromSync.append(DatabaseConnection(name: "Orders", type: .mysql))
        viewModel.excludeFromSyncProvider = .tableproSync
        #expect(WelcomeAlerts.excludeFromSync(viewModel).content?.title == "Exclude 2 Connections from TablePro Sync?")
    }

    @Test("A failed connect is a failure alert, unless a fix is one click away")
    func connectionFailure() throws {
        let fixture = try WelcomeLibraryFixture()
        let viewModel = fixture.viewModel
        viewModel.connectionErrorTitle = "Couldn't Connect to “Billing”"
        viewModel.connectionError = "Connection refused"
        let plain = WelcomeAlerts.connectionFailure(viewModel)
        #expect(plain.failure?.title == "Couldn't Connect to “Billing”")
        #expect(plain.failure?.message == "Connection refused")

        viewModel.connectionErrorRecovery = PendingConnectionRecovery(
            action: .openLocalNetworkSettings,
            connection: DatabaseConnection(name: "Billing", type: .mysql)
        )
        let fixable = try #require(WelcomeAlerts.connectionFailure(viewModel).content)
        #expect(fixable.title == "Couldn't Connect to “Billing”")
        #expect(fixable.kind == .command("Open System Settings"))
    }
}
