//
//  ChangeReviewFailureTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

// The grid's Review Changes when Save's statements can't be built.
@MainActor
struct ChangeReviewFailureTests {
    private static func staged(_ name: String, in database: String) -> DatabaseTreeTableRef {
        DatabaseTreeTableRef(database: database, schema: nil, table: TestFixtures.makeTableInfo(name: name))
    }

    @Test("A failed build shows its reason and lists no statement")
    func failedBuildListsNoStatement() {
        let fixture = CoordinatorFixture()
        let coordinator = fixture.coordinator
        coordinator.toolbarState.previewStatements = ["DELETE FROM orders;"]

        coordinator.generatePreviewSQL(
            pendingTruncates: [],
            pendingDeletes: [Self.staged("orders", in: "shop"), Self.staged("events", in: "logs")],
            tableOperationOptions: [:]
        )

        #expect(coordinator.activeSheet?.id == ActiveSheet.sqlPreview.id)
        #expect(coordinator.toolbarState.previewStatements.isEmpty)
        #expect(coordinator.toolbarState.previewFailure == DatabaseError.writeSpansDatabases.localizedDescription)
    }

    @Test("The next review drops the last one's failure")
    func nextReviewClearsTheFailure() {
        let fixture = CoordinatorFixture()
        fixture.coordinator.presentChangeReview([], failure: "Refused")
        fixture.coordinator.presentChangeReview(["DROP TABLE orders;"])

        #expect(fixture.coordinator.toolbarState.previewStatements == ["DROP TABLE orders;"])
        #expect(fixture.coordinator.toolbarState.previewFailure == nil)
    }
}
