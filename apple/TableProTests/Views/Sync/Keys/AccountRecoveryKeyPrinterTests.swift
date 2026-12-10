//
//  AccountRecoveryKeyPrinterTests.swift
//  TableProTests
//

import AppKit
import Foundation
import PDFKit
@testable import TablePro
import Testing

@MainActor
struct AccountRecoveryKeyPrinterTests {
    private static let groups = FakeAccountKeyFlows.recoveryKey.split(separator: "-").map(String.init)

    @Test("The page holds the title, every group and the warning, on one page")
    func pageHoldsTheKey() throws {
        let data = try #require(AccountRecoveryKeyPrinter.pageData(groups: Self.groups))
        let document = try #require(PDFDocument(data: data))
        #expect(document.pageCount == 1)
        let text = try #require(document.string)
        #expect(text.contains(String(localized: "TablePro Recovery Key")))
        for group in Self.groups {
            #expect(text.contains(group), "group \(group) is missing")
        }
        let warning = String(
            localized: "Keep this page somewhere safe. With it, someone signed in to your TablePro account can read what TablePro Sync keeps for you."
        )
        // The sentence wraps, and each wrap is a line break in the page's text.
        #expect(text.contains(warning.prefix(20)))
    }

    @Test("Printing to a file gives one page that holds every group")
    func printedPageHoldsTheKey() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("recovery-key-\(UUID().uuidString).pdf")
        defer { try? FileManager.default.removeItem(at: url) }
        let info = NSPrintInfo()
        info.jobDisposition = .save
        info.dictionary()[NSPrintInfo.AttributeKey.jobSavingURL] = url
        let operation = try #require(AccountRecoveryKeyPrinter.printOperation(groups: Self.groups, printInfo: info))
        operation.showsPrintPanel = false
        operation.showsProgressPanel = false

        #expect(operation.run())
        let printed = try Data(contentsOf: url)
        let document = try #require(PDFDocument(data: printed))
        #expect(document.pageCount == 1)
        let text = try #require(document.string)
        for group in Self.groups {
            #expect(text.contains(group), "group \(group) is missing")
        }
        Attachment.record(printed, named: "recovery-key-printed.pdf")
    }
}
