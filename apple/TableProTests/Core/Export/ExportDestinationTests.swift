import Foundation
@testable import TablePro
import Testing

struct ExportDestinationTests {
    private func temporaryURL() -> URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("destination-\(UUID().uuidString).sql")
    }

    @Test("A new or replaced file is the written one")
    func writtenFile() throws {
        let url = temporaryURL()
        defer { try? FileManager.default.removeItem(at: url) }
        let created = ExportDestination(url)
        try Data("a".utf8).write(to: url)
        #expect(created.writtenFile == url)

        let replaced = ExportDestination(url)
        try Data("b".utf8).write(to: url, options: .atomic)
        #expect(replaced.writtenFile == url)
    }

    @Test("A name the format left alone is not the written file, even when an older file has it")
    func untouchedName() throws {
        let url = temporaryURL()
        defer { try? FileManager.default.removeItem(at: url) }
        #expect(ExportDestination(url).writtenFile == nil)
        try Data("older export".utf8).write(to: url)
        #expect(ExportDestination(url).writtenFile == nil)
    }
}
