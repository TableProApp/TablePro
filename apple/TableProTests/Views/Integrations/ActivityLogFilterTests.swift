//
//  ActivityLogFilterTests.swift
//  TableProTests
//

import Foundation
import Testing

@testable import TablePro

struct ActivityLogFilterTests {
    @Test("The default filter is the last 7 days and nothing else")
    func defaultIsLastSevenDays() {
        let filter = ActivityLogFilter.default

        #expect(filter.range == .last7Days)
        #expect(filter.token == nil)
        #expect(filter.client == nil)
        #expect(filter.category == nil)
        #expect(filter.isDefault)
    }

    @Test("Any narrowed field, or another range, is not the default")
    func narrowedIsNotDefault() {
        var byRange = ActivityLogFilter.default
        byRange.range = .all
        var byClient = ActivityLogFilter.default
        byClient.client = "Cursor"
        var byCategory = ActivityLogFilter.default
        byCategory.category = .query

        #expect(!byRange.isDefault)
        #expect(!byClient.isDefault)
        #expect(!byCategory.isDefault)
    }

    @Test("An empty log on first launch says no activity yet, not that the filters match nothing")
    func firstLaunchIsNoActivityYet() {
        let state = ActivityLogEmptyState.resolve(visibleCount: 0, searchText: "", filter: .default, loggedCount: 0)

        #expect(state == .noActivityYet)
    }

    @Test("Older entries hidden by the default range are offered, not denied")
    func olderEntriesAreOffered() {
        let state = ActivityLogEmptyState.resolve(visibleCount: 0, searchText: "", filter: .default, loggedCount: 12)

        #expect(state == .nothingRecent(.last7Days))
    }

    @Test("A narrowed filter with no rows says the filters match nothing")
    func narrowedFilterMatchesNothing() {
        var filter = ActivityLogFilter.default
        filter.client = "Cursor"

        let state = ActivityLogEmptyState.resolve(visibleCount: 0, searchText: "", filter: filter, loggedCount: 12)

        #expect(state == .noMatches)
    }

    @Test("A search with no rows names the search, and any visible row means no empty state")
    func searchAndRows() {
        let searched = ActivityLogEmptyState.resolve(
            visibleCount: 0,
            searchText: "  orders ",
            filter: .default,
            loggedCount: 3
        )
        let shown = ActivityLogEmptyState.resolve(visibleCount: 2, searchText: "", filter: .default, loggedCount: 3)

        #expect(searched == .noSearchResults("orders"))
        #expect(shown == ActivityLogEmptyState.none)
    }
}

@MainActor
struct ActivityLogCopyTests {
    @Test("Copy and Copy Details write the same lines, and leave out what the entry does not have")
    func detailsText() {
        let id = UUID()
        let full = IntegrationsActivityLogPane.detailsText(
            for: AuditEntry(
                category: .query,
                connectionId: id,
                action: "execute_query",
                outcome: "success",
                details: "SELECT 1",
                clientName: "Cursor"
            ),
            connectionName: { $0 == id ? "Shop" : nil }
        )
        #expect(full.contains(String(format: String(localized: "Action: %@"), "execute_query")))
        #expect(full.contains(String(format: String(localized: "Client: %@"), "Cursor")))
        #expect(full.contains(String(format: String(localized: "Connection: %@"), "Shop")))
        #expect(full.contains(String(format: String(localized: "Details: %@"), "SELECT 1")))

        let bare = IntegrationsActivityLogPane.detailsText(
            for: AuditEntry(category: .query, action: "list_tables", outcome: "success"),
            connectionName: { _ in nil }
        )
        #expect(bare.components(separatedBy: "\n").count == 4)
    }
}
