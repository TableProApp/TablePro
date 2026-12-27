import Foundation
import TableProFFI
import TableProPluginKit

// A second way through the connection's own tunnel, for a listener that sends the connection to another address.
nonisolated final class OracleEngineForwarder: EngineForwarder {
    typealias Open = @Sendable (_ host: String, _ port: Int) async throws -> PluginForwardedEndpoint

    private let open: Open

    init(open: @escaping Open) {
        self.open = open
    }

    func openForward(host: String, port: UInt16, reply: EngineForwardReply) {
        let open = open
        Task {
            guard let localPort = await Self.localPort(to: host, port: port, open: open) else { return reply.refused() }
            reply.opened(localPort: localPort)
        }
    }

    static func localPort(to host: String, port: UInt16, open: Open) async -> UInt16? {
        guard let endpoint = try? await open(host, Int(port)), let localPort = UInt16(exactly: endpoint.port),
              localPort > 0 else { return nil }
        return localPort
    }
}
