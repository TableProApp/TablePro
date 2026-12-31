import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct ExportStagingTests {
    private struct Failure: Error {}

    private func withFolder(_ body: (URL) async throws -> Void) async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("staging-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        try await body(folder)
    }

    private func contents(of folder: URL) throws -> [String: String] {
        let names = try FileManager.default.contentsOfDirectory(atPath: folder.path)
        return try Dictionary(uniqueKeysWithValues: names.map {
            ($0, try String(contentsOf: folder.appendingPathComponent($0), encoding: .utf8))
        })
    }

    // Writes beside the name it was given, as Parquet and split SQL do.
    private func write(_ text: String, named name: String, beside url: URL) throws {
        try Data(text.utf8).write(to: url.deletingLastPathComponent().appendingPathComponent(name))
    }

    @Test("A format that fails after its first file leaves the files already in the folder")
    func failureKeepsOlderFiles() async throws {
        try await withFolder { folder in
            let destination = folder.appendingPathComponent("dump.parquet")
            try write("old users", named: "dump.users.parquet", beside: destination)

            await #expect(throws: Failure.self) {
                _ = try await ExportStaging.write(to: destination, confirmingReplacementOf: { _ in true }) { url in
                    try write("new users", named: "dump.users.parquet", beside: url)
                    throw Failure()
                }
            }
            #expect(try contents(of: folder) == ["dump.users.parquet": "old users"])
        }
    }

    @Test("Every file the save panel didn't ask about is asked about once before it is replaced", arguments: [true, false])
    func asksOnceBeforeReplacing(_ answer: Bool) async throws {
        try await withFolder { folder in
            let destination = folder.appendingPathComponent("dump.sql")
            let older = ["dump.sql", "dump.part1.sql", "dump.part2.sql", "other.sql"]
            for name in older { try write("old", named: name, beside: destination) }

            var asked: [[String]] = []
            let files = try? await ExportStaging.write(to: destination, confirmingReplacementOf: {
                asked.append($0)
                return answer
            }) { url in
                for part in [10, 2, 1] { try write("new", named: "dump.part\(part).sql", beside: url) }
            }

            #expect(asked == [["dump.part1.sql", "dump.part2.sql"]])
            #expect(files?.map(\.lastPathComponent) == (answer ? ["dump.part1.sql", "dump.part2.sql", "dump.part10.sql"] : nil))
            var expected = Dictionary(uniqueKeysWithValues: older.map { ($0, "old") })
            if answer { for part in [1, 2, 10] { expected["dump.part\(part).sql"] = "new" } }
            #expect(try contents(of: folder) == expected)
        }
    }

    @Test("The name chosen in the save panel is replaced without a second question")
    func chosenNameIsNotAskedAgain() async throws {
        try await withFolder { folder in
            let destination = folder.appendingPathComponent("orders.csv")
            try write("old", named: "orders.csv", beside: destination)

            let files = try await ExportStaging.write(to: destination, confirmingReplacementOf: { _ in
                Issue.record("Asked about the chosen name")
                return false
            }) { url in
                #expect(url.lastPathComponent == "orders.csv")
                try write("new", named: "orders.csv", beside: url)
            }

            #expect(files.map(\.lastPathComponent) == ["orders.csv"])
            #expect(try contents(of: folder) == ["orders.csv": "new"])
        }
    }

    @Test("A link is written through, and stays a link")
    func linkedFileIsReplacedWhereItIs() async throws {
        try await withFolder { folder in
            let elsewhere = folder.appendingPathComponent("elsewhere")
            try FileManager.default.createDirectory(at: elsewhere, withIntermediateDirectories: true)
            let real = elsewhere.appendingPathComponent("real.csv")
            try Data("old".utf8).write(to: real)
            let link = folder.appendingPathComponent("orders.csv")
            try FileManager.default.createSymbolicLink(at: link, withDestinationURL: real)

            let files = try await ExportStaging.write(to: link, confirmingReplacementOf: { _ in false }) { url in
                try write("new", named: "orders.csv", beside: url)
            }

            #expect(files.map(\.lastPathComponent) == ["orders.csv"])
            #expect(try contents(of: elsewhere) == ["real.csv": "new"])
            #expect((try? FileManager.default.destinationOfSymbolicLink(atPath: link.path)) != nil)
        }
    }

    @Test("A write error names the file the person chose, not the temporary one")
    func writeErrorNamesTheChosenFile() async throws {
        try await withFolder { folder in
            let destination = folder.appendingPathComponent("orders.csv")
            let error = await #expect(throws: PluginExportError.self) {
                _ = try await ExportStaging.write(to: destination, confirmingReplacementOf: { _ in true }) { url in
                    throw PluginExportError.fileWriteFailed(url.path)
                }
            }
            guard case .fileWriteFailed(let path)? = error else {
                Issue.record("The error changed kind")
                return
            }
            #expect(path == destination.path)
        }
    }

    @Test("A file that can't be put in place puts back the ones replaced before it")
    func failedPublishPutsFilesBack() async throws {
        try await withFolder { folder in
            let destination = folder.appendingPathComponent("dump.parquet")
            let locked = folder.appendingPathComponent("dump.b.parquet")
            for name in ["a", "b"] { try write("old", named: "dump.\(name).parquet", beside: destination) }
            try FileManager.default.setAttributes([.immutable: true], ofItemAtPath: locked.path)
            defer { try? FileManager.default.setAttributes([.immutable: false], ofItemAtPath: locked.path) }

            await #expect(throws: (any Error).self) {
                _ = try await ExportStaging.write(to: destination, confirmingReplacementOf: { _ in true }) { url in
                    for name in ["0", "a", "b"] { try write("new", named: "dump.\(name).parquet", beside: url) }
                }
            }
            #expect(try contents(of: folder) == ["dump.a.parquet": "old", "dump.b.parquet": "old"])
        }
    }
}
