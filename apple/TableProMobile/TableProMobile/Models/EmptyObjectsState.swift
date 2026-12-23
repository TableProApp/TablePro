import Foundation

// What an Objects list with nothing in it says, and the commands that lead out of it. Each one is offered elsewhere on
// the screen under the same rule.
nonisolated struct EmptyObjectsState: Equatable, Sendable {
    enum Action: Hashable, Sendable {
        case tryAgain
        case switchDatabase
        case switchSchema
        case runSQLFile
        case importFile
    }

    struct Offers: Equatable, Sendable {
        var otherDatabases = false
        var otherSchemas = false
        var runsSQLFile = false
        var importsFiles = false
    }

    let title: String
    let message: String
    let actions: [Action]

    // `listFailed`: the server refused the list, so nobody knows whether the database is empty.
    init(noun: DatabaseObjectNoun, listsOneSchema: Bool, listFailed: Bool, offers: Offers) {
        var actions: [Action] = []
        if listFailed { actions.append(.tryAgain) }
        if offers.otherDatabases { actions.append(.switchDatabase) }
        if offers.otherSchemas { actions.append(.switchSchema) }
        if listFailed {
            title = String(localized: "List Not Loaded")
            message = String(localized: "The server did not return what this database holds.")
        } else {
            title = noun.noneTitle
            message = listsOneSchema ? String(localized: "This schema has no tables.") : noun.noneInDatabase
            if offers.runsSQLFile { actions.append(.runSQLFile) }
            if offers.importsFiles { actions.append(.importFile) }
        }
        self.actions = actions
    }
}
