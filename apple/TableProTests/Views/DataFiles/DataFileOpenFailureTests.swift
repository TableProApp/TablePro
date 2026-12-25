//
//  DataFileOpenFailureTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import Testing

@MainActor
struct DataFileOpenFailureTests {
    @Test("A file that won't open offers Try Again, then Show in Finder")
    func failureOffersItsNextSteps() {
        var performed: [String] = []
        let content = StatePaneContent(DataFileContentView.failureState(
            message: "The file is damaged.",
            onTryAgain: { performed.append("retry") },
            onShowInFinder: { performed.append("reveal") }
        ))
        #expect(content.kind == .failed)
        #expect(content.message == "The file is damaged.")
        #expect(content.actions.map { $0.title } == ["Try Again", "Show in Finder"])

        content.actions.forEach { $0.perform() }
        #expect(performed == ["retry", "reveal"])
    }

    @Test("Try Again opens a file that is back in place")
    func tryAgainReadsTheFile() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("DataFileOpenFailureTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("orders.csv")
        let document = DataFileDocument()
        defer { document.close() }
        document.fileURL = url
        document.controller.load(url: url, kind: try #require(DataFileKind.classify(url)))
        await document.controller.waitForPendingWork()
        guard case .failed = document.controller.loadState else {
            Issue.record("The missing file loaded as \(document.controller.loadState)")
            return
        }

        try Data("id,total\n1,10\n".utf8).write(to: url)
        document.tryOpeningAgain()
        await document.controller.waitForPendingWork()

        #expect(document.controller.loadState == .loaded)
        #expect(document.controller.columnNames.displayNames == ["id", "total"])
    }
}
