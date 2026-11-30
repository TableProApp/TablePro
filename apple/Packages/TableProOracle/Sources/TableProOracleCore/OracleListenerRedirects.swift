import Foundation

public enum OracleListenerRedirects: Sendable {
    case dialTarget
    // The dial is a tunnel's forward, and the target is an address only the tunnel's far side reaches.
    case forwardThroughTunnel(@Sendable (_ host: String, _ port: Int) async throws -> (host: String, port: Int))
    // The tunnel carries one address only.
    case notFollowed
}

public extension OracleListenerRedirects {
    // A tunnel that opens more forwards follows a redirect through one; any other tunnel names the target instead.
    static func forDial(
        throughTunnel: Bool,
        openForward: (@Sendable (_ host: String, _ port: Int) async throws -> (host: String, port: Int))?
    ) -> OracleListenerRedirects {
        if let openForward {
            return .forwardThroughTunnel(openForward)
        }
        return throughTunnel ? .notFollowed : .dialTarget
    }
}

// Why a hop through the tunnel never dialed, kept apart from a hop that failed after it dialed.
public enum OracleRedirectForwardFailure: Error, Sendable, Equatable {
    case targetIsAnAddress
    case tunnel(detail: String)
}

enum OracleRedirectForward {
    static func dialAddress(
        _ open: @escaping @Sendable (_ host: String, _ port: Int) async throws -> (host: String, port: Int),
        tls: OracleTLSDescription
    ) -> @Sendable (_ host: String, _ port: Int) async throws -> (host: String, port: Int) {
        { host, port in
            // NIOSSL matches an address only against the peer it dialed, which is the forward on this device.
            if tls.mode == .verifyIdentity, OracleTLSMapper.isIPAddress(host) {
                throw OracleRedirectForwardFailure.targetIsAnAddress
            }
            do {
                return try await open(host, port)
            } catch let cancellation as CancellationError {
                throw cancellation
            } catch {
                throw OracleRedirectForwardFailure.tunnel(detail: error.localizedDescription)
            }
        }
    }
}
