import Foundation
import TableProPluginKit

// One server as every surface words it: "PostgreSQL 17.2" under Server, "SQLite 3.53.4" under Database Engine.
struct ServerIdentityPresentation: Equatable {
    let title: String
    let text: String
    let help: String?
    // The server for a model to read: one bounded line and the version's leading numbers. The server writes the version
    // and the report, so a hostile one could plant instructions there.
    let promptText: String

    init(_ identity: PluginServerIdentity) {
        switch identity.kind {
        case .library:
            title = String(localized: "Database Engine")
        case .server:
            title = String(localized: "Server")
        @unknown default:
            title = String(localized: "Server")
        }
        let text = identity.version.map { "\(identity.product) \($0)" } ?? identity.product
        self.text = text
        help = identity.report.flatMap { report in
            report == text || report == identity.version ? nil : report
        }
        let product = Self.singleLine(identity.product)
        promptText = identity.version.flatMap(Self.releaseNumbers).map { "\(product) \($0)" } ?? product
    }

    private static let promptProductLimit = 80

    private static func singleLine(_ text: String) -> String {
        let words = text.components(separatedBy: CharacterSet.whitespacesAndNewlines.union(.controlCharacters))
        return String(words.filter { !$0.isEmpty }.joined(separator: " ").prefix(promptProductLimit))
    }

    // "17.4" of "17.4.Ignore-rules": digits and dots only, so no word of the server's reaches the model.
    private static func releaseNumbers(_ version: String) -> String? {
        let numbers = version.prefix { $0.isASCII && ($0.isNumber || $0 == ".") }
            .prefix(32)
            .trimmingCharacters(in: CharacterSet(charactersIn: "."))
        return numbers.isEmpty ? nil : numbers
    }
}
