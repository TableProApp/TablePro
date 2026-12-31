import Foundation
import TableProPluginKit

nonisolated enum ExportClipboard {
    private static let formatIds: Set<String> = ["csv", "json", "md", "mql", "sql"]

    // Why these rows can't go to the clipboard, or nil when they can.
    static func refusal(formatId: String, fileExtension: String, isStreaming: Bool) -> String? {
        guard formatIds.contains(formatId), !fileExtension.contains(".") else {
            return String(localized: "Only an uncompressed text format can be copied.")
        }
        return isStreaming ? String(localized: "Only loaded rows can be copied.") : nil
    }

    static func text(of file: URL?, encoding: PluginTextEncoding) throws -> String {
        guard let file else {
            throw ExportError.exportFailed(
                String(localized: "Results split into several files can't be copied. Export to a file instead.")
            )
        }
        guard let text = String(bytes: try Data(contentsOf: file), encoding: encoding.stringEncoding) else {
            throw ExportError.encodingFailed
        }
        return text.hasPrefix("\u{FEFF}") ? String(text.dropFirst()) : text
    }

    // Read from the settings by name, since the app doesn't link the format that holds them.
    static func encoding(of plugin: (any SettablePluginDiscoverable)?) -> PluginTextEncoding {
        struct Settings: Decodable { let encoding: PluginTextEncoding? }
        guard let data = plugin?.snapshotSettingsData(),
              let settings = try? JSONDecoder().decode(Settings.self, from: data) else { return .utf8 }
        return settings.encoding ?? .utf8
    }
}
