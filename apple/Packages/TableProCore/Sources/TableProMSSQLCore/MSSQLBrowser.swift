import Darwin
import Foundation
import TableProCoreTypes

// SQL Server Browser, which gives the TCP port of a named instance: the CLNT_UCAST_INST request of MC-SQLR.
// FreeTDS has a lookup of its own, but it runs under the lock every login takes, cannot be cancelled and tries for 16 s.
public struct MSSQLBrowser: Sendable {
    public static let standard = MSSQLBrowser(port: 1_434, waitMilliseconds: 1_000)
    static let tries = 3
    static let timeoutMilliseconds = 4_000
    private static let maximumNameLength = 32
    private static let maximumAddresses = 8
    private static let queue = DispatchQueue(
        label: "com.TablePro.mssql.browser",
        qos: .userInitiated,
        attributes: .concurrent
    )

    let port: UInt16
    let waitMilliseconds: Int

    // The host and port to dial: as given, or for `HOST\NAME` with no port of its own the port the instance listens on
    // now. The host stays the one the user named, which the certificate and the Kerberos principal are checked against.
    public func endpoint(
        host: String,
        port: Int,
        withinMilliseconds limit: Int
    ) async throws -> (host: String, port: Int) {
        let server = ServerInstanceName(host)
        guard let instance = server.instanceToFind(port: port) else {
            return (server.host, port)
        }
        guard Self.canAsk(for: instance) else { throw MSSQLInstanceLookupError.invalidName }
        let noAnswer = MSSQLInstanceLookupError.noAnswer(host: server.host, instance: instance)
        let found = try await runCancellableBlocking(
            on: Self.queue,
            deadline: .milliseconds(max(1, min(limit, Self.timeoutMilliseconds))),
            timeoutError: { noAnswer },
            work: { try self.ask(server.host, for: instance) }
        )
        switch found {
        case .port(let port):
            return (server.host, port)
        case .noTCP:
            throw MSSQLInstanceLookupError.tcpDisabled(host: server.host, instance: instance)
        case nil:
            throw noAnswer
        }
    }

    static func canAsk(for instance: String) -> Bool {
        (1...maximumNameLength).contains(instance.utf8.count)
            && instance.utf8.allSatisfy { (0x21...0x7E).contains($0) }
            && !instance.contains { "\\;,:".contains($0) }
    }

    // Every address is asked at once, and the first usable answer wins.
    private func ask(_ host: String, for instance: String) throws -> MSSQLBrowserAnswer? {
        var sockets = try connectedSockets(to: host)
        defer { sockets.forEach { close($0) } }
        let request = [0x04] + Array(instance.utf8) + [0x00]
        for _ in 0..<Self.tries {
            sockets.removeAll { socket in
                guard send(socket, request, request.count, 0) != request.count else { return false }
                close(socket)
                return true
            }
            if let answer = listen(on: &sockets, for: instance) { return answer }
            if sockets.isEmpty { return nil }
        }
        return nil
    }

    private func connectedSockets(to host: String) throws -> [Int32] {
        var hints = addrinfo()
        hints.ai_socktype = SOCK_DGRAM
        hints.ai_protocol = IPPROTO_UDP
        var list: UnsafeMutablePointer<addrinfo>?
        guard getaddrinfo(host, String(port), &hints, &list) == 0 else {
            throw MSSQLInstanceLookupError.hostNotFound(host)
        }
        defer { freeaddrinfo(list) }
        return sequence(first: list) { $0?.pointee.ai_next }
            .prefix { $0 != nil }
            .compactMap { $0?.pointee }
            .prefix(Self.maximumAddresses)
            .compactMap { address in
                let socket = Darwin.socket(address.ai_family, address.ai_socktype, address.ai_protocol)
                guard socket >= 0 else { return nil }
                // Connected, so the system drops a datagram from any other address or port.
                guard fcntl(socket, F_SETFL, O_NONBLOCK) == 0,
                      connect(socket, address.ai_addr, address.ai_addrlen) == 0
                else {
                    close(socket)
                    return nil
                }
                return socket
            }
    }

    private func listen(on sockets: inout [Int32], for instance: String) -> MSSQLBrowserAnswer? {
        let deadline = MSSQLConnectDeadline(timeoutMilliseconds: waitMilliseconds)
        // One byte more than an answer may hold shows one that is too long.
        var datagram = [UInt8](
            repeating: 0,
            count: MSSQLBrowserAnswer.headerLength + MSSQLBrowserAnswer.maximumDataLength + 1
        )
        while !sockets.isEmpty, deadline.remainingMilliseconds > 0 {
            var waiting = sockets.map { pollfd(fd: $0, events: Int16(POLLIN), revents: 0) }
            guard poll(&waiting, nfds_t(waiting.count), Int32(deadline.remainingMilliseconds)) > 0 else { continue }
            for ready in waiting where ready.revents != 0 {
                let length = recv(ready.fd, &datagram, datagram.count, 0)
                if length >= 0 {
                    if let answer = MSSQLBrowserAnswer(datagram: Array(datagram.prefix(length)), instance: instance) {
                        return answer
                    }
                } else if errno != EAGAIN, errno != EINTR {
                    // Nothing listens on that address.
                    close(ready.fd)
                    sockets.removeAll { $0 == ready.fd }
                }
            }
        }
        return nil
    }
}
