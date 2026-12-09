//
//  ConnectionFieldHelpTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct ConnectionFieldHelpTests {
    private static func traits(defaultHost: String? = nil, defaultPort: Int = 5_432) -> ConnectionTypeTraits {
        var traits = ConnectionTypeTraits(type: DatabaseType(rawValue: "Probe"))
        traits.defaultHost = defaultHost
        traits.defaultPort = defaultPort
        return traits
    }

    @Test("Host says an empty field means this Mac only when the engine's default host is this Mac", arguments: [
        (nil, true), ("localhost", true), ("127.0.0.1", true), ("::1", true), ("db.example.com", false),
    ])
    func hostHelp(defaultHost: String?, isThisMac: Bool) {
        let help = ConnectionFieldHelp.host(Self.traits(defaultHost: defaultHost), transport: nil)
        if isThisMac {
            #expect(help == String(localized: "The server's address. Leave empty for this Mac."))
        } else {
            #expect(help == String(localized: "The server's address."))
        }
    }

    @Test("Through a tunnel an empty host is the far end's, never this Mac", arguments: ConnectionTunnelKind.allCases)
    func hostHelpThroughATunnel(transport: ConnectionTunnelKind) {
        #expect(ConnectionFieldHelp.host(Self.traits(defaultHost: "localhost"), transport: transport)
            == String(localized: "The server's address."))
    }

    @Test("Port names the engine's usual port, and says nothing when there is none")
    func portHelp() {
        #expect(ConnectionFieldHelp.port(Self.traits(defaultPort: 5_432)) == String(
            format: String(localized: "Keep %@ unless the server uses another port."),
            "5432"
        ))
        #expect(ConnectionFieldHelp.port(Self.traits(defaultPort: 0)) == nil)
    }

    @Test("The database row says what the name is for")
    func databaseHelp() {
        #expect(ConnectionFieldHelp.database == String(localized: "Opens first when you connect."))
    }
}
