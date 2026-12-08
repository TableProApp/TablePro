//
//  CopyObjectsTransferResultTests.swift
//  TableProTests
//

import Foundation
import Testing

@testable import TablePro

@MainActor
struct CopyObjectsTransferResultTests {
    private let orders = ObjectCopySelection(kind: .table, name: "orders", schema: "public")
    private let items = ObjectCopySelection(kind: .table, name: "items", schema: "public")

    @Test("A copy with one failed object of two finishes with issues and lists the failure as the report")
    func partialCopy() throws {
        let run = ObjectCopyRunResult(
            outcomes: [
                ObjectCopyObjectOutcome(selection: orders, rowsCopied: 3, error: nil),
                ObjectCopyObjectOutcome(selection: items, rowsCopied: 0, error: "permission denied")
            ],
            rowsCopied: 3,
            cancelled: false,
            createdDatabase: nil
        )
        let result = CopyObjectsResultView.transferResult(run)
        #expect(result.outcome == .succeededWithIssues)
        #expect(result.title == String(localized: "Copy finished with errors"))
        let details = try #require(result.details)
        #expect(details.copied.contains("permission denied"))
        #expect(details.copied.contains(items.qualifiedName))
    }

    @Test("A stopped copy reports what it wrote as stopped, with no report box")
    func stoppedCopy() {
        let run = ObjectCopyRunResult(
            outcomes: [ObjectCopyObjectOutcome(selection: orders, rowsCopied: 3, error: nil)],
            rowsCopied: 3,
            cancelled: true,
            createdDatabase: nil
        )
        let result = CopyObjectsResultView.transferResult(run)
        #expect(result.outcome == .stopped)
        #expect(result.details == nil)
        #expect(!result.message.isEmpty)
    }

    @Test("A copy where every object failed is a failure")
    func failedCopy() {
        let run = ObjectCopyRunResult(
            outcomes: [ObjectCopyObjectOutcome(selection: orders, rowsCopied: 0, error: "syntax error")],
            rowsCopied: 0,
            cancelled: false,
            createdDatabase: nil
        )
        #expect(CopyObjectsResultView.transferResult(run).outcome == .failed)
    }
}
