//
//  AssistantSuggestions.swift
//  TablePro
//

import Foundation

// Three questions a new conversation offers, built from the connection's own tables, as Xcode's coding assistant offers
// suggested prompts. A connection with no tables loaded yet gets ones that need none.
enum AssistantSuggestions {
    static func prompts(tables: [String]) -> [String] {
        let named = tables.filter { !$0.isEmpty }
        let overview = String(localized: "What does each table in this database hold?")
        guard let first = named.first else {
            return [
                overview,
                String(localized: "Which tables have no primary key?"),
                String(localized: "Write a query that counts the rows in each table"),
            ]
        }
        let latest = String(format: String(localized: "Show the latest rows in %@"), first)
        guard named.count > 1 else {
            return [overview, latest, String(format: String(localized: "Which columns in %@ are indexed?"), first)]
        }
        return [overview, latest, String(format: String(localized: "How are %1$@ and %2$@ related?"), first, named[1])]
    }
}
