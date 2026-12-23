//
//  ClipboardServiceTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProPluginKit
import Testing
import UniformTypeIdentifiers

@MainActor
struct ClipboardServiceTests {
    private static let csvType = NSPasteboard.PasteboardType("public.comma-separated-values-text")
    private static let tsvType = NSPasteboard.PasteboardType("public.utf8-tab-separated-values-text")
    private static let gridRowsType = NSPasteboard.PasteboardType("com.TablePro.gridRows")

    @Test("writeCsv writes string, utf8PlainText, and the CSV UTI")
    func writeCsvWritesCsvUti() {
        let provider = NSPasteboardClipboardProvider()
        let csv = "id,name\n1,alice\n"
        provider.writeCsv(csv)

        let pb = NSPasteboard.general
        #expect(pb.string(forType: .string) == csv)
        #expect(pb.string(forType: NSPasteboard.PasteboardType(UTType.utf8PlainText.identifier)) == csv)
        #expect(pb.string(forType: Self.csvType) == csv)
    }

    @Test("writeCsv does not write the gridRows marker (CSV is not a grid paste)")
    func writeCsvSkipsGridRowsMarker() {
        let provider = NSPasteboardClipboardProvider()
        provider.writeCsv("a,b\n")
        let pb = NSPasteboard.general
        #expect(pb.types?.contains(Self.gridRowsType) != true)
    }

    @Test("writeCsv does not write the TSV UTI (avoids spreadsheet auto-paste-as-TSV)")
    func writeCsvSkipsTsvUti() {
        let provider = NSPasteboardClipboardProvider()
        provider.writeCsv("a,b\n")
        let pb = NSPasteboard.general
        #expect(pb.string(forType: Self.tsvType) == nil)
    }

    @Test("writeRows round-trips structured grid rows through readGridRows losslessly")
    func writeRowsRoundTripsStructuredRows() {
        let provider = NSPasteboardClipboardProvider()
        let payload = GridRowsClipboardPayload(
            columns: ["id", "name", "blob"],
            rows: [
                [.text("1"), .text("Smith, John"), .null],
                [.text("2"), .text("NULL"), .bytes(Data([0x01, 0x02, 0xFF]))],
            ]
        )
        provider.writeRows(tsv: "1\tSmith, John\tNULL", html: nil, gridRows: payload)

        #expect(provider.readGridRows() == payload)
    }

    @Test("The private payload round-trips through the binary coder, marks and absent cells included")
    func binaryCodingRoundTrips() throws {
        let payload = GridRowsClipboardPayload(
            columns: ["id", "name", "blob"],
            rows: [
                [.text("1"), .text("Smith, John"), .null],
                [.text("2"), .null, .bytes(Data([0x00, 0x7F, 0xFF]))],
            ],
            absentCells: [1: [1]],
            expressionCells: [0: [0]]
        )

        let data = try #require(GridRowsPasteboardCoding.encode(payload))
        #expect(GridRowsPasteboardCoding.decode(data) == payload)
    }

    @Test("The lazy row write puts the text on at once and serves the HTML and private payload on demand")
    func lazyRowWriteServesOnDemand() throws {
        let provider = NSPasteboardClipboardProvider()
        let payload = GridRowsClipboardPayload(columns: ["id", "name"], rows: [[.text("1"), .text("Alice")]])
        provider.writeRows(
            tsv: "id\tname\n1\tAlice",
            lazyHTML: { "<table><tr><td>1</td><td>Alice</td></tr></table>" },
            lazyGridRows: { payload }
        )

        let pb = NSPasteboard.general
        #expect(pb.string(forType: .string) == "id\tname\n1\tAlice")
        #expect(pb.string(forType: Self.tsvType) == "id\tname\n1\tAlice")
        #expect(pb.string(forType: .html)?.contains("Alice") == true)
        #expect(provider.readGridRows() == payload)
    }

    @Test("A headerless lazy write advertises no HTML type, so an HTML reader never gets an empty promise")
    func headerlessLazyWriteAdvertisesNoHtml() {
        let provider = NSPasteboardClipboardProvider()
        let payload = GridRowsClipboardPayload(columns: ["id", "name"], rows: [[.text("1"), .text("Alice")]])
        provider.writeRows(tsv: "1\tAlice", lazyHTML: nil, lazyGridRows: { payload })

        let pb = NSPasteboard.general
        #expect(pb.types?.contains(.html) != true)
        #expect(pb.types?.contains(Self.gridRowsType) == true)
        #expect(pb.string(forType: .string) == "1\tAlice")
        #expect(provider.readGridRows() == payload)
    }

    @Test("writeCells writes the text and round-trips the fields, NULL included")
    func writeCellsRoundTripsFields() {
        let provider = NSPasteboardClipboardProvider()
        let cells = GridCellsClipboardPayload(text: "NULL\tNULL", fields: [[nil, "NULL"]])
        provider.writeCells(cells)

        #expect(provider.readText() == "NULL\tNULL")
        #expect(provider.readGridCells() == cells)
    }

    @Test("Expression marks round-trip, and a copy written before them decodes with none")
    func expressionMarksAreOptional() throws {
        let rows = GridRowsClipboardPayload(columns: ["at"], rows: [[.text("now()")]], expressionCells: [0: [0]])
        let cells = GridCellsClipboardPayload(text: "now()", fields: [["now()"]], expressionFields: [0: [0]])
        #expect(try JSONDecoder().decode(GridRowsClipboardPayload.self, from: JSONEncoder().encode(rows)) == rows)
        #expect(try JSONDecoder().decode(GridCellsClipboardPayload.self, from: JSONEncoder().encode(cells)) == cells)

        var olderRows = try #require(
            JSONSerialization.jsonObject(with: JSONEncoder().encode(rows)) as? [String: Any]
        )
        olderRows.removeValue(forKey: "expressionCells")
        let decodedRows = try JSONDecoder().decode(
            GridRowsClipboardPayload.self, from: JSONSerialization.data(withJSONObject: olderRows)
        )
        #expect(decodedRows.rows == rows.rows)
        #expect(decodedRows.expressionCells == nil)

        let decodedCells = try JSONDecoder().decode(
            GridCellsClipboardPayload.self, from: Data(#"{"text":"now()","fields":[["now()"]]}"#.utf8)
        )
        #expect(decodedCells.fields == [["now()"]])
        #expect(decodedCells.expressionFields == nil)
    }

    @Test("A later plain write drops the fields with the text they described")
    func writeTextClearsFields() {
        let provider = NSPasteboardClipboardProvider()
        provider.writeCells(GridCellsClipboardPayload(text: "NULL", fields: [[nil]]))
        provider.writeText("other")

        #expect(provider.readGridCells() == nil)
    }

    @Test("A promised type is built when it is read, and what it copied is let go once another copy replaces it")
    func promisesEndWithTheCopy() {
        final class CopiedRows: Sendable {
            let data = Data("rows".utf8)
        }
        let pasteboard = NSPasteboard.withUniqueName()
        defer { pasteboard.releaseGlobally() }
        weak var copied: CopiedRows?
        let provider: LazyPasteboardDataProvider = {
            let rows = CopiedRows()
            copied = rows
            return LazyPasteboardDataProvider([Self.gridRowsType: { rows.data }, Self.csvType: { rows.data }])
        }()
        let item = NSPasteboardItem()
        item.setDataProvider(provider, forTypes: [Self.gridRowsType, Self.csvType])
        pasteboard.clearContents()
        pasteboard.writeObjects([item])

        #expect(pasteboard.data(forType: Self.gridRowsType) == Data("rows".utf8))
        #expect(copied != nil)

        pasteboard.clearContents()

        #expect(copied == nil)
        withExtendedLifetime(provider) {}
    }
}

extension GlobalStateSuites {
    @Suite(.recordingClipboard)
    @MainActor
    struct ClipboardSecretWriteTests {
        @Test("A secret copy through the shared service reaches the provider's concealed write")
        func secretWriteReachesTheProvider() throws {
            let clipboard = try #require(RecordingClipboard.current)

            ClipboardService.shared.writeSecretText("postgresql://app:hunter2@db.example.com/app")

            #expect(clipboard.secretWrites == ["postgresql://app:hunter2@db.example.com/app"])
            #expect(clipboard.text == "postgresql://app:hunter2@db.example.com/app")
        }
    }
}
