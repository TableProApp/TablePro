import Foundation

// SVR_RESP, MC-SQLR 2.2.5, about one instance. It is unauthenticated, so only a port is taken from it.
enum MSSQLBrowserAnswer: Equatable {
    static let maximumDataLength = 1_024
    static let headerLength = 3
    private static let kind: UInt8 = 0x05

    case port(Int)
    // The instance is described with no TCP endpoint.
    case noTCP

    init?(datagram: [UInt8], instance: String) {
        guard datagram.count >= Self.headerLength, datagram[0] == Self.kind else { return nil }
        let data = datagram.dropFirst(Self.headerLength)
        let declared = Int(datagram[1]) | Int(datagram[2]) << 8
        guard data.count == declared, data.count <= Self.maximumDataLength else { return nil }
        let separator = UInt8(ascii: ";")
        guard data.suffix(2) == [separator, separator] else { return nil }
        // The server's name may be in its own code page, so only the fields read here have to be text.
        var fields = data.dropLast(2).split(separator: separator, omittingEmptySubsequences: false)
            .map { String(bytes: $0, encoding: .utf8) }[...]

        func value(of name: String) -> String?? {
            guard fields.count >= 2, fields.removeFirst() == name else { return nil }
            return .some(fields.removeFirst())
        }
        guard value(of: "ServerName") != nil,
              value(of: "InstanceName")??.lowercased() == instance.lowercased(),
              value(of: "IsClustered") != nil,
              value(of: "Version") != nil
        else { return nil }

        var port: Int?
        while let transport = fields.popFirst() {
            guard let endpoint = fields.popFirst() else { return nil }
            switch transport {
            case "tcp":
                guard port == nil, let parsed = endpoint.flatMap(Self.portNumber) else { return nil }
                port = parsed
            case "np", "via", "rpc", "spx", "adsp":
                continue
            default:
                return nil
            }
        }
        self = port.map { .port($0) } ?? .noTCP
    }

    private static func portNumber(_ text: String) -> Int? {
        guard !text.isEmpty, text.utf8.allSatisfy({ (UInt8(ascii: "0")...UInt8(ascii: "9")).contains($0) }),
              let port = Int(text), (1...65_535).contains(port)
        else { return nil }
        return port
    }
}
