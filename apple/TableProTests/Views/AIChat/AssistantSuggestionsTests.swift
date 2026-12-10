//
//  AssistantSuggestionsTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct AssistantSuggestionsTests {
    @Test("A new conversation offers three prompts that name the connection's tables")
    func promptsNameTables() {
        let prompts = AssistantSuggestions.prompts(tables: ["customers", "orders", "products"])
        #expect(prompts.count == 3)
        #expect(prompts.contains("Show the latest rows in customers"))
        #expect(prompts.contains("How are customers and orders related?"))
    }

    @Test("One table, or none loaded yet, still gives three prompts")
    func promptsWithFewTables() {
        #expect(AssistantSuggestions.prompts(tables: ["orders"]).count == 3)
        #expect(AssistantSuggestions.prompts(tables: ["orders"]).contains("Which columns in orders are indexed?"))
        let none = AssistantSuggestions.prompts(tables: [])
        #expect(none.count == 3)
        #expect(Set(none).count == 3)
    }
}
