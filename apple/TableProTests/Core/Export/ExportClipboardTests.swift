import Foundation
import SwiftUI
@testable import TablePro
import TableProPluginKit
import Testing

private final class EncodingPlugin: SettablePluginDiscoverable {
    private let settings: String

    init(settings: String) {
        self.settings = settings
    }

    @MainActor
    func settingsView() -> AnyView? { nil }

    func snapshotSettingsData() -> Data? { Data(settings.utf8) }
}

struct ExportClipboardTests {
    private func file(holding data: Data) throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("copy-\(UUID().uuidString)")
        try data.write(to: url)
        return url
    }

    @Test("Loaded rows in a text format can be copied", arguments: ["csv", "json", "md", "mql", "sql"])
    func textFormats(_ format: String) {
        #expect(ExportClipboard.refusal(formatId: format, fileExtension: format, isStreaming: false) == nil)
        #expect(ExportClipboard.refusal(formatId: format, fileExtension: format, isStreaming: true) != nil)
        #expect(ExportClipboard.refusal(formatId: format, fileExtension: "\(format).gz", isStreaming: false) != nil)
    }

    @Test("A binary format can't be copied")
    func binaryFormats() {
        #expect(ExportClipboard.refusal(formatId: "xlsx", fileExtension: "xlsx", isStreaming: false) != nil)
    }

    @Test("The text is read in the encoding it was written in, without its byte order mark")
    func readsTheEncoding() throws {
        let marked = try file(holding: Data(PluginTextEncoding.utf8.byteOrderMark) + Data("café".utf8))
        let western = try file(holding: #require("café €".data(using: .windowsCP1252)))
        defer { for url in [marked, western] { try? FileManager.default.removeItem(at: url) } }

        #expect(try ExportClipboard.text(of: marked, encoding: .utf8) == "café")
        #expect(try ExportClipboard.text(of: western, encoding: .windowsCP1252) == "café €")
        #expect(throws: ExportError.self) { try ExportClipboard.text(of: western, encoding: .utf8) }
    }

    @Test("An export split into several files is refused rather than copied in part")
    func splitExport() {
        #expect(throws: ExportError.self) { try ExportClipboard.text(of: nil, encoding: .utf8) }
    }

    @Test("The encoding comes from the format's settings, and is UTF-8 for a format that has none")
    func settingsEncoding() {
        #expect(ExportClipboard.encoding(of: EncodingPlugin(settings: #"{"encoding":"isoLatin1"}"#)) == .isoLatin1)
        #expect(ExportClipboard.encoding(of: EncodingPlugin(settings: #"{"indent":2}"#)) == .utf8)
        #expect(ExportClipboard.encoding(of: nil) == .utf8)
    }
}
