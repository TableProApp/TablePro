import Foundation
@testable import TableProMobile
import TableProModels
import Testing

@MainActor
@Suite("Connection form keeps the fields it does not show")
struct ConnectionFormViewModelPreservationTests {
    @Test("Saving an edit keeps the order, color, icon, timeout, favorite and extra tags")
    func keepsUneditedFields() {
        let first = UUID()
        let second = UUID()
        let stored = DatabaseConnection(
            name: "Prod",
            type: .postgresql,
            host: "db.example.com",
            port: 5_432,
            color: .red,
            iconName: "flame",
            queryTimeoutSeconds: 30,
            tagIds: [first, second],
            sortOrder: 7,
            isFavorite: true
        )
        let viewModel = ConnectionFormViewModel(editing: stored)
        viewModel.name = "Production"

        let built = viewModel.buildConnection()

        #expect(built.id == stored.id)
        #expect(built.name == "Production")
        #expect(built.sortOrder == 7)
        #expect(built.color == .red)
        #expect(built.iconName == "flame")
        #expect(built.queryTimeoutSeconds == 30)
        #expect(built.isFavorite)
        #expect(built.tagIds == [first, second])
    }

    @Test("A new connection saves the icon picked in the form")
    func newConnectionSavesIcon() {
        let viewModel = ConnectionFormViewModel()
        viewModel.host = "db.example.com"
        viewModel.iconName = "server.rack"

        #expect(viewModel.buildConnection().iconName == "server.rack")
        #expect(ConnectionFormViewModel().buildConnection().iconName == nil)
    }

    @Test("The legacy read-only flag follows the Safe Mode level")
    func readOnlyFollowsSafeMode() {
        let stored = DatabaseConnection(name: "Prod", type: .mysql, isReadOnly: true, safeModeLevel: .readOnly)
        let viewModel = ConnectionFormViewModel(editing: stored)
        viewModel.safeModeLevel = .off

        #expect(!viewModel.buildConnection().isReadOnly)
    }

    @Test("Tag edits keep the record's order, drop what was removed, add what is new, and never bring back a tag removed elsewhere")
    func tagSelection() {
        let first = UUID()
        let second = UUID()
        let picked = UUID()
        let elsewhere = UUID()

        #expect(ConnectionFormEdits.tagIds([first, second, picked], from: [first, second], over: [first, second]) == [first, second, picked])
        #expect(ConnectionFormEdits.tagIds([second], from: [first, second], over: [first, second]) == [second])
        #expect(ConnectionFormEdits.tagIds([first], from: [first], over: [elsewhere, first]) == [elsewhere, first])
        #expect(ConnectionFormEdits.tagIds([picked, first], from: [first], over: [first]) == [first, picked])
        #expect(ConnectionFormEdits.tagIds([first], from: [], over: [first, first]) == [first])
        #expect(ConnectionFormEdits.tagIds([first, second, picked], from: [first, second], over: [second]) == [second, picked])
    }
}
