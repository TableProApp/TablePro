import Foundation
import OracleNIO
import os
@testable import TableProOracleCore
import Testing

// A listener on loopback that reads one CONNECT, answers it with `reply` and waits for the client to hang up, the way a
// SCAN listener answers with a REDIRECT and a listener that does not know the service answers with a REFUSE.
private final class AnsweringListener: @unchecked Sendable {
    let port: Int
    private let descriptor: Int32
    private let source: any DispatchSourceRead
    private let accepts = OSAllocatedUnfairLock(initialState: 0)

    var accepted: Int { accepts.withLock { $0 } }

    init(reply: Data) throws {
        let descriptor = socket(AF_INET, SOCK_STREAM, 0)
        guard descriptor >= 0 else { throw POSIXError(.EMFILE) }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(descriptor, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        var assigned = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let named = withUnsafeMutablePointer(to: &assigned) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(descriptor, $0, &length) }
        }
        guard bound == 0, listen(descriptor, 4) == 0, named == 0 else {
            Darwin.close(descriptor)
            throw POSIXError(.EADDRNOTAVAIL)
        }
        self.descriptor = descriptor
        port = Int(UInt16(bigEndian: assigned.sin_port))

        let accepts = self.accepts
        let source = DispatchSource.makeReadSource(fileDescriptor: descriptor, queue: DispatchQueue(label: "AnsweringListener"))
        source.setEventHandler {
            let client = accept(descriptor, nil, nil)
            guard client >= 0 else { return }
            accepts.withLock { $0 += 1 }
            DispatchQueue.global().async { Self.answer(client, with: reply) }
        }
        source.setCancelHandler { Darwin.close(descriptor) }
        self.source = source
        source.resume()
    }

    deinit {
        source.cancel()
    }

    private static func answer(_ client: Int32, with reply: Data) {
        defer { Darwin.close(client) }
        guard let connect = readPacket(client) else { return }
        // Connect data past 230 bytes comes in a DATA packet of its own.
        let dataLength = Int(connect[24]) << 8 | Int(connect[25])
        if connect.count < 74 + dataLength, readPacket(client) == nil { return }
        _ = reply.withUnsafeBytes { write(client, $0.baseAddress, reply.count) }
        var drain = [UInt8](repeating: 0, count: 512)
        while read(client, &drain, drain.count) > 0 {}
    }

    private static func readPacket(_ client: Int32) -> [UInt8]? {
        guard let header = readExactly(client, count: 8) else { return nil }
        let length = Int(header[0]) << 8 | Int(header[1])
        guard length >= 8, let body = readExactly(client, count: length - 8) else { return nil }
        return header + body
    }

    private static func readExactly(_ client: Int32, count: Int) -> [UInt8]? {
        var bytes = [UInt8](repeating: 0, count: count)
        var filled = 0
        while filled < count {
            let read = bytes[filled...].withUnsafeMutableBytes { Darwin.read(client, $0.baseAddress, $0.count) }
            guard read > 0 else { return nil }
            filled += read
        }
        return bytes
    }
}

private enum TNSReply {
    // A 19c or later REDIRECT holds only the data length; the address comes in the DATA packet after it.
    static func redirect(toHost host: String, port: Int) -> Data {
        let address = "(ADDRESS=(PROTOCOL=TCP)(HOST=\(host))(PORT=\(port)))"
        let payload = Array("\(address)\0(DESCRIPTION=(CONNECT_DATA=(SERVICE_NAME=orcl)))".utf8)
        var bytes: [UInt8] = []
        append(10, to: &bytes)
        append(0, to: &bytes)
        bytes += [5, 0x02]
        append(0, to: &bytes)
        append(payload.count, to: &bytes)
        append(10 + payload.count, to: &bytes)
        append(0, to: &bytes)
        bytes += [6, 0]
        append(0, to: &bytes)
        append(0x0040, to: &bytes)
        return Data(bytes + payload)
    }

    static func refuse(code: Int) -> Data {
        let text = Array("(DESCRIPTION=(TMP=)(VSNNUM=0)(ERR=\(code)))".utf8)
        var bytes: [UInt8] = []
        append(12 + text.count, to: &bytes)
        append(0, to: &bytes)
        bytes += [4, 0]
        append(0, to: &bytes)
        bytes += [0, 0]
        append(text.count, to: &bytes)
        return Data(bytes + text)
    }

    private static func append(_ value: Int, to bytes: inout [UInt8]) {
        bytes += [UInt8(value >> 8 & 0xFF), UInt8(value & 0xFF)]
    }
}

private struct ForwardRefused: LocalizedError {
    var errorDescription: String? { "The SSH server could not connect to node2.invalid:1531." }
}

@Suite(.timeLimit(.minutes(1)))
struct OracleRedirectThroughTunnelTests {
    private func options(port: Int, forward: @escaping @Sendable (String, Int) async throws -> (host: String, port: Int))
        -> OracleConnectionOptions {
        OracleConnectionOptions(
            host: "127.0.0.1",
            port: port,
            user: "scott",
            password: "tiger",
            serviceName: "orcl",
            loginTimeoutSeconds: 10,
            listenerRedirects: .forwardThroughTunnel(forward)
        )
    }

    private func connectError(_ options: OracleConnectionOptions) async -> OracleCoreError? {
        do {
            try await OracleCoreConnection(options: options).connect()
            return nil
        } catch {
            return error as? OracleCoreError
        }
    }

    @Test func aRedirectBehindATunnelDialsTheForwardTheTunnelOpensAndNamesTheTarget() async throws {
        let target = try AnsweringListener(reply: TNSReply.refuse(code: 12_514))
        let scan = try AnsweringListener(reply: TNSReply.redirect(toHost: "node2.invalid", port: 1_531))
        let asked = OSAllocatedUnfairLock(initialState: [String]())

        let error = await connectError(options(port: scan.port) { [targetPort = target.port] host, port in
            asked.withLock { $0.append("\(host):\(port)") }
            return ("127.0.0.1", targetPort)
        })

        #expect(error == .listenerRedirectFailed(
            .refused(detail: OracleListenerRefusal.detail(code: 12_514)), target: "node2.invalid:1531"
        ))
        #expect(asked.withLock { $0 } == ["node2.invalid:1531"])
        #expect(target.accepted == 1)
    }

    @Test func aForwardTheTunnelCannotOpenSaysSoAndDialsNothing() async throws {
        let scan = try AnsweringListener(reply: TNSReply.redirect(toHost: "node2.invalid", port: 1_531))

        let error = await connectError(options(port: scan.port) { _, _ in throw ForwardRefused() })

        #expect(error == .listenerRedirectFailed(
            .forwardFailed(detail: "The SSH server could not connect to node2.invalid:1531."), target: "node2.invalid:1531"
        ))
        #expect(scan.accepted == 1)
    }

    @Test func theTunnelDecidesWhetherARedirectIsFollowed() throws {
        let forward: @Sendable (String, Int) async throws -> (host: String, port: Int) = { host, port in (host, port) }
        guard case .dialTarget = OracleListenerRedirects.forDial(throughTunnel: false, openForward: nil) else {
            Issue.record("a direct dial follows the redirect itself")
            return
        }
        guard case .notFollowed = OracleListenerRedirects.forDial(throughTunnel: true, openForward: nil) else {
            Issue.record("a tunnel that carries one address does not follow")
            return
        }
        guard case .forwardThroughTunnel = OracleListenerRedirects.forDial(throughTunnel: true, openForward: forward) else {
            Issue.record("a tunnel that opens forwards follows through one")
            return
        }

        let direct = try OracleCoreConnection.configuration(for: OracleConnectionOptions(
            host: "scan.example.com", user: "scott", password: "tiger"
        ))
        #expect(direct.redirectDialAddress == nil)
        let forwarded = try OracleCoreConnection.configuration(for: OracleConnectionOptions(
            host: "127.0.0.1", user: "scott", password: "tiger", listenerRedirects: .forwardThroughTunnel(forward)
        ))
        #expect(forwarded.followsListenerRedirects)
        #expect(forwarded.redirectDialAddress != nil)
    }

    @Test func verifyIdentityRefusesAnAddressTargetBeforeAnyForwardOpens() async {
        let opened = OSAllocatedUnfairLock(initialState: 0)
        let dial = OracleRedirectForward.dialAddress(
            { host, port in
                opened.withLock { $0 += 1 }
                return (host, port)
            },
            tls: OracleTLSDescription(mode: .verifyIdentity, serverName: "scan.example.com")
        )

        await #expect(throws: OracleRedirectForwardFailure.targetIsAnAddress) {
            _ = try await dial("10.0.0.12", 1_521)
        }
        #expect(opened.withLock { $0 } == 0)
        let named = try? await dial("node2.example.com", 1_521)
        #expect(named?.host == "node2.example.com")
        #expect(opened.withLock { $0 } == 1)
    }

    @Test func aForwardFailureReadsAsTheTunnelsOwnWords() {
        let tunnel = OracleRedirectError(
            reason: .targetUnreachable, host: "node2", port: 1_521,
            underlying: OracleRedirectForwardFailure.tunnel(detail: "The SSH server could not connect to node2:1521.")
        )
        #expect(OracleConnectFailureMapping.redirectError(tunnel) == .listenerRedirectFailed(
            .forwardFailed(detail: "The SSH server could not connect to node2:1521."), target: "node2:1521"
        ))
        let address = OracleRedirectError(
            reason: .targetUnreachable, host: "10.0.0.12", port: 1_521,
            underlying: OracleRedirectForwardFailure.targetIsAnAddress
        )
        #expect(OracleConnectFailureMapping.redirectError(address) == .listenerRedirectFailed(
            .needsHostName, target: "10.0.0.12:1521"
        ))
    }
}
