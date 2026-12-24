// One type field and one type popover (SC-15): the database's own types first, the column's type found however the
// catalog spells it, and free entry kept.

import Foundation
import SwiftUI
@testable import TablePro
import Testing

@MainActor
struct TypeFieldTests {
    private let suggestions = TypeSuggestions(
        engine: ["Numeric": ["integer", "bigint"], "String": ["text", "varchar"]],
        userDefined: ["public.order_status"]
    )

    @Test("User-defined types come first, then the engine's groups in order")
    func groups() {
        #expect(suggestions.groups.map(\.name) == [String(localized: "User-Defined"), "Numeric", "String"])
        #expect(suggestions.count == 5)
    }

    @Test("Typing filters every group and drops the ones left empty")
    func filters() {
        let filtered = suggestions.filtered("INT")
        #expect(filtered.groups.map(\.name) == ["Numeric"])
        #expect(filtered.groups.first?.types == ["integer", "bigint"])
        #expect(suggestions.filtered("  ").count == 5)
        #expect(suggestions.filtered("zzz").isEmpty)
    }

    @Test("A column typed order_status is the catalog's public.order_status")
    func currentMatchesQualified() {
        #expect(TypeSuggestions.isCurrent("public.order_status", current: "order_status"))
        #expect(TypeSuggestions.isCurrent("integer", current: "INTEGER"))
        #expect(!TypeSuggestions.isCurrent("integer", current: "bigint"))
        #expect(!TypeSuggestions.isCurrent("integer", current: ""))
    }

    @Test("Return sets the selected type, else the text as typed")
    func returnCommitsTypedText() {
        #expect(TypePickerContentView.committedValue(selected: "bigint", typed: "big") == "bigint")
        #expect(TypePickerContentView.committedValue(selected: nil, typed: " varchar(50) ") == "varchar(50)")
        #expect(TypePickerContentView.committedValue(selected: nil, typed: "  ") == nil)
    }

    @Test("Before macOS 15 the same groups fill the pull-down beside the field")
    func menuGroups() {
        let groups = TypeField.menuGroups(suggestions)
        #expect(groups.map(\.header) == suggestions.groups.map(\.name))
        #expect(Set(groups.flatMap(\.items).map(\.id)).count == 5)
    }

    @Test("In a sheet, typing and picking both write the draft")
    func sheetFieldWritesItsBinding() {
        final class Draft {
            var type = ""
        }
        let draft = Draft()
        let field = TypeField(
            label: "Type",
            text: Binding(get: { draft.type }, set: { draft.type = $0 }),
            identifier: "test-type",
            databaseType: .postgresql,
            scope: nil,
            prompt: "integer"
        )
        field.onType("int")
        #expect(draft.type == "int")
        field.onPick("public.order_status")
        #expect(draft.type == "public.order_status")
    }
}
