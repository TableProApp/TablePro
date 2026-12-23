import Foundation
@testable import TableProMobile
import TableProModels
import Testing

struct EmptyObjectsStateTests {
    private let everything = EmptyObjectsState.Offers(
        otherDatabases: true, otherSchemas: true, runsSQLFile: true, importsFiles: true
    )

    private func state(
        _ type: DatabaseType = .mysql,
        listsOneSchema: Bool = false,
        listFailed: Bool = false,
        offers: EmptyObjectsState.Offers = EmptyObjectsState.Offers()
    ) -> EmptyObjectsState {
        EmptyObjectsState(
            noun: DatabaseObjectNoun(type: type), listsOneSchema: listsOneSchema, listFailed: listFailed, offers: offers
        )
    }

    @Test("Another database comes first, then the ways to fill this one")
    func ordersTheWaysOut() {
        #expect(state(offers: everything).actions == [.switchDatabase, .switchSchema, .runSQLFile, .importFile])
    }

    @Test("Only what the connection has is offered")
    func offersOnlyWhatIsThere() {
        #expect(state().actions.isEmpty)
        #expect(state(offers: .init(otherDatabases: true)).actions == [.switchDatabase])
        #expect(state(offers: .init(runsSQLFile: true)).actions == [.runSQLFile])
    }

    @Test("The empty list is named as the engine names what it holds")
    func namesTheObjects() {
        #expect(state(.postgresql).title == String(localized: "No Tables"))
        #expect(state(.mongodb).title == String(localized: "No Collections"))
        #expect(state(.redis).title == String(localized: "No Keys"))
        #expect(state(.redis).message == String(localized: "This database has no keys."))
    }

    @Test("A list of one schema says nothing about the rest of the database")
    func oneSchema() {
        #expect(state(.postgresql, listsOneSchema: true).message == String(localized: "This schema has no tables."))
        #expect(state(.mysql).message == String(localized: "This database has no tables."))
    }

    @Test("A list the server refused is not an empty database, and nothing offers to fill it")
    func refusedList() {
        let refused = state(listFailed: true, offers: everything)
        #expect(refused.title != state().title)
        #expect(refused.actions == [.tryAgain, .switchDatabase, .switchSchema])
    }
}
