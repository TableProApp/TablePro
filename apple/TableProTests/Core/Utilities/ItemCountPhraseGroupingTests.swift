//
//  ItemCountPhraseGroupingTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct ItemCountPhraseGroupingTests {
    @Test("A large count is grouped the way the person's region writes numbers")
    func countsFollowTheRegion() {
        let grouped = 12_345.formatted(.number.locale(.current))
        #expect(ItemCountPhrase.rows(12_345).contains(grouped))
        #expect(BulkDeleteConfirmation(deletedRowCount: 12_345, tableName: "orders", preview: nil).title.contains(grouped))
    }
}
