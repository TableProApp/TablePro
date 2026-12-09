//
//  ConnectionFieldHelp.swift
//  TablePro
//

import Foundation

// The line under a server row's title, for someone who has not filled in a connection before.
enum ConnectionFieldHelp {
    private static let thisMac: Set<String> = ["localhost", "127.0.0.1", "::1"]

    // An empty host connects to the engine's default host, so "this Mac" holds only when that default is a loopback.
    static func host(_ traits: ConnectionTypeTraits) -> String {
        let fallback = (traits.defaultHost ?? "localhost").lowercased()
        return thisMac.contains(fallback)
            ? String(localized: "The server's address. Leave empty for this Mac.")
            : String(localized: "The server's address.")
    }

    static func port(_ traits: ConnectionTypeTraits) -> String? {
        guard traits.defaultPort > 0 else { return nil }
        return String(format: String(localized: "Keep %@ unless the server uses another port."), traits.defaultPortText)
    }

    static var database: String {
        String(localized: "Opens first when you connect.")
    }
}
