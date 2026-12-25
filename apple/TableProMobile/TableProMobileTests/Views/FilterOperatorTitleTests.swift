import Foundation
@testable import TableProMobile
import TableProModels
import TableProUIModels
import Testing

@MainActor
struct FilterOperatorTitleTests {
    @Test("Each operator has the Mac's name")
    func operatorsHaveTheMacsNames() {
        let names: [FilterOperator: String] = [
            .equal: "equals",
            .notEqual: "does not equal",
            .greaterThan: "greater than",
            .greaterThanOrEqual: "greater or equal",
            .lessThan: "less than",
            .lessThanOrEqual: "less or equal",
            .like: "matches pattern (LIKE)",
            .notLike: "does not match pattern (LIKE)",
            .isNull: "has no value (NULL)",
            .isNotNull: "has a value",
            .in: "in list",
            .notIn: "not in list",
            .between: "between",
            .contains: "contains",
            .startsWith: "starts with",
            .endsWith: "ends with"
        ]
        #expect(names.count == FilterOperator.allCases.count)
        for (filterOperator, name) in names {
            #expect(filterOperator.displayName == name)
        }
    }

    @Test("Commands and search fields use the words of the Mac")
    func sharedWords() {
        #expect(String(localized: LibraryStartAction.addConnection.title) == "New Connection…")
        #expect(String(localized: LibraryStartAction.importConnections.title) == "Import Connections…")
        #expect(DatabaseObjectNoun.table.searchPrompt == "Search Tables")
    }
}
