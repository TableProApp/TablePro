import Foundation
import Testing

@testable import TablePro

struct TransferFileDropTests {
    private let formats = [
        ImportFormatOption(id: "sql", name: "SQL", acceptedFileExtensions: ["sql", "gz"]),
        ImportFormatOption(id: "csv", name: "CSV", acceptedFileExtensions: ["csv", "tsv"]),
        ImportFormatOption(id: "json", name: "JSON", acceptedFileExtensions: ["json", "jsonl"])
    ]

    private func readsRows(_ formatId: String) -> Bool? {
        switch formatId {
        case "sql": return false
        case "csv", "json": return true
        default: return nil
        }
    }

    private func file(_ name: String) -> URL {
        URL(fileURLWithPath: "/tmp/transfer-drop/\(name)")
    }

    private func folder() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("transfer-drop-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        try Data("a,b\n1,2\n".utf8).write(to: url.appendingPathComponent("orders.csv"))
        try Data("{}".utf8).write(to: url.appendingPathComponent("notes.txt"))
        return url
    }

    private func resolve(_ urls: [URL], _ rule: TransferDropRule) -> ImportBatchFiles.Resolution {
        TransferFileDrop.resolve(urls, rule: rule, formats: formats, readsRows: readsRows)
    }

    @Test("The SQL import sheet takes the first script and leaves row files out")
    func scriptTarget() {
        let resolution = resolve([file("orders.csv"), file("dump.sql"), file("seed.sql")], .script)
        #expect(resolution.files == [ImportBatchFiles.File(url: file("dump.sql"), formatId: "sql")])
        #expect(Set(resolution.leftOut) == [file("orders.csv"), file("seed.sql")])
    }

    @Test("The row import sheet takes one row file and refuses a script")
    func rowsTarget() {
        let resolution = resolve([file("dump.sql"), file("people.json")], .rows)
        #expect(resolution.files == [ImportBatchFiles.File(url: file("people.json"), formatId: "json")])
        #expect(resolve([file("dump.sql")], .rows).files.isEmpty)
    }

    @Test("The row import sheet refuses a folder, as its Change File panel does")
    func rowsTargetRefusesFolder() throws {
        let folder = try folder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let resolution = resolve([folder], .rows)
        #expect(resolution.files.isEmpty)
        #expect(resolution.leftOut == [folder])
    }

    @Test("The batch import list takes every row file, opens a folder, and names the rest left out")
    func rowFilesTarget() throws {
        let folder = try folder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let resolution = resolve([file("people.json"), file("dump.sql"), folder], .rowFiles)
        #expect(resolution.files.map(\.formatId) == ["json", "csv"])
        #expect(resolution.leftOut.map(\.lastPathComponent) == ["dump.sql", "notes.txt"])
    }

    @Test("The restore sheet takes one dump file of any name and refuses a folder unless the engine restores one")
    func dumpTarget() throws {
        let folder = try folder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let plain = resolve([file("prod.dump"), file("other.dump")], .dump(acceptsFolder: false))
        #expect(plain.files.map(\.url) == [file("prod.dump")])
        #expect(plain.leftOut == [file("other.dump")])

        #expect(resolve([folder], .dump(acceptsFolder: false)).files.isEmpty)
        #expect(resolve([folder], .dump(acceptsFolder: true)).files.map(\.url) == [folder])
    }

    @Test("Only the batch list takes several files")
    func onlyBatchTakesSeveral() {
        #expect(TransferDropRule.rowFiles.takesSeveral)
        #expect(!TransferDropRule.rows.takesSeveral)
        #expect(!TransferDropRule.script.takesSeveral)
        #expect(!TransferDropRule.dump(acceptsFolder: true).takesSeveral)
    }
}
