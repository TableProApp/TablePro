import CMariaDB
import Darwin
import Foundation
import TableProMySQLCore
import TableProPluginKit
import Testing

// Against the Connector/C 3.4.4 the plugin links, with a loopback server that never offers TLS and
// asks for the password in cleartext, as a man in the middle that strips TLS would. The certificate checks
// through a tunnel run against a TLS server in apple/scripts/probes/check-mariadb-tls-modes.sh.
@Suite(.timeLimit(.minutes(1)))
struct MariaDBTLSModeTests {
    private static let secret = "iam-token-or-password"

    @Test(
        "Required refuses a server without TLS before the password or token is sent",
        arguments: [false, true]
    )
    func requiredRefusesPlaintextServer(signsInWithToken: Bool) async throws {
        let server = try PlaintextMySQLServer()
        defer { server.close() }
        async let session = server.serveOneSession()
        let connection = connection(port: server.port, mode: .required, cleartext: signsInWithToken)

        let error = await #expect(throws: SSLHandshakeError.self) { try await connection.connect() }

        guard case .serverRequiresPlaintext = error else {
            Issue.record("Expected serverRequiresPlaintext, got \(String(describing: error))")
            return
        }
        let served = await session
        #expect(!served.sawLogin)
        #expect(!served.sawInPlaintext(Self.secret))
    }

    // Preferred asks for TLS outright first, so a server without it sees one attempt end before the sign-in.
    @Test("Preferred still signs in to a server without TLS that takes the hashed password")
    func preferredFallsBack() async throws {
        let server = try PlaintextMySQLServer(asksForCleartext: false)
        defer { server.close() }
        async let sessions = server.serve(sessions: 2)
        let connection = connection(port: server.port, mode: .preferred, cleartext: false)

        try await connection.connect()
        connection.disconnect()

        let served = await sessions
        #expect(!served[0].sawLogin)
        #expect(served[1].loggedIn)
    }

    // Connector/C 3.4.4 reads a requested TLS as an established one for caching_sha2_password's full authentication.
    @Test("Preferred never sends the typed password to a server without TLS that asks for full SHA-2 authentication")
    func preferredKeepsPasswordFromFullSHA2Auth() async throws {
        let server = try PlaintextMySQLServer(asksForFullSHA2Auth: true)
        defer { server.close() }
        async let sessions = server.serve(sessions: 2)
        let connection = connection(port: server.port, mode: .preferred, cleartext: false)

        _ = try? await connection.connect()

        let served = await sessions
        #expect(!served.contains { $0.loggedIn || $0.sawInPlaintext(Self.secret) })
    }

    @Test("Behind the Cloud SQL Auth Proxy, which encrypts the hop itself, a token asked for in plain text is sent")
    func securedTunnelSendsPlaintextPassword() async throws {
        let server = try PlaintextMySQLServer()
        defer { server.close() }
        async let session = server.serveOneSession()
        let connection = MariaDBPluginConnection(
            transport: .tcp(host: "127.0.0.1", port: UInt32(server.port)),
            user: "app",
            password: Self.secret,
            database: "",
            sslConfig: SSLConfiguration(mode: .disabled),
            enableCleartextPlugin: true,
            tunnelSecuresTransport: true
        )

        try await connection.connect()
        connection.disconnect()

        let served = await session
        #expect(served.loggedIn)
    }

    // Preferred tries again with TLS required, which this server cannot give, so it connects twice.
    @Test(
        "Disabled and Preferred refuse a server without TLS that asks for the password in plain text",
        arguments: [(SSLMode.disabled, 1), (SSLMode.preferred, 2)]
    )
    func plaintextPasswordNeedsTLS(mode: SSLMode, connects: Int) async throws {
        let server = try PlaintextMySQLServer()
        defer { server.close() }
        async let sessions = server.serve(sessions: connects)
        let connection = connection(port: server.port, mode: mode, cleartext: false)

        let error = await #expect(throws: (any Error).self) { try await connection.connect() }

        #expect(error?.localizedDescription == MySQLPlaintextPassword.refusalMessage)
        let served = await sessions
        #expect(!served.contains { $0.loggedIn || $0.sawInPlaintext(Self.secret) })
    }

    @Test("The kill connection keeps TLS when the session had it, and Preferred becomes Required there")
    func killConnectionMode() {
        #expect(MariaDBTLSMode.killConnectionMode(.preferred, sessionUsedTLS: true) == .required)
        #expect(MariaDBTLSMode.killConnectionMode(.preferred, sessionUsedTLS: false) == .disabled)
        #expect(MariaDBTLSMode.killConnectionMode(.required, sessionUsedTLS: true) == .required)
        #expect(MariaDBTLSMode.killConnectionMode(.verifyCa, sessionUsedTLS: true) == .verifyCa)
        #expect(MariaDBTLSMode.killConnectionMode(.disabled, sessionUsedTLS: false) == .disabled)
    }

    @Test(
        "Through a tunnel's forward, a verify mode hands the server's name to the verification callback",
        arguments: [SSLMode.verifyCa, .verifyIdentity]
    )
    func verifyModeCarriesTheServerName(mode: SSLMode) throws {
        let handle = try #require(mysql_init(nil))
        defer { mysql_close(handle) }
        let name = try #require(MariaDBTLSServerName("db.example.com"))

        withExtendedLifetime(name) {
            MariaDBTLSMode.apply(mode, serverName: name, to: handle)

            #expect(Self.serverName(on: handle) == "db.example.com")
            #expect(Self.option(MYSQL_OPT_SSL_ENFORCE, on: handle))
            #expect(Self.option(MYSQL_OPT_SSL_VERIFY_SERVER_CERT, on: handle))
        }
    }

    @Test("A mode that checks no certificate gets no server name", arguments: [SSLMode.disabled, .preferred, .required])
    func otherModesCarryNoServerName(mode: SSLMode) throws {
        let handle = try #require(mysql_init(nil))
        defer { mysql_close(handle) }
        let name = try #require(MariaDBTLSServerName("db.example.com"))

        withExtendedLifetime(name) {
            MariaDBTLSMode.apply(mode, serverName: name, to: handle)

            #expect(Self.serverName(on: handle) == nil)
        }
    }

    @Test("A direct dial gets no server name, so Verify Identity checks the host it dials")
    func directDialCarriesNoServerName() throws {
        let handle = try #require(mysql_init(nil))
        defer { mysql_close(handle) }

        MariaDBTLSMode.apply(.verifyIdentity, serverName: MariaDBTLSServerName(nil), to: handle)

        #expect(Self.serverName(on: handle) == nil)
        #expect(Self.option(MYSQL_OPT_SSL_VERIFY_SERVER_CERT, on: handle))
        #expect(MariaDBTLSServerName("") == nil)
    }

    @Test("Only a TCP dial to a tunnel's loopback forward takes the pre-tunnel host as the name to check")
    func serverNameComesOnlyFromATunnel() {
        let tunneled = Self.config(host: "127.0.0.1", fields: ["preTunnelHost": "db.example.com"])
        let direct = Self.config(host: "db.corp.example", fields: ["preTunnelHost": "evil.example"])
        let socket = Self.config(host: "localhost", fields: ["preTunnelHost": "db.example.com"])

        #expect(MariaDBTLSMode.serverName(for: tunneled, transport: .tcp(host: "127.0.0.1", port: 3_306)) == "db.example.com")
        #expect(MariaDBTLSMode.serverName(for: direct, transport: .tcp(host: "db.corp.example", port: 3_306)) == nil)
        #expect(MariaDBTLSMode.serverName(for: socket, transport: .unixSocket(path: "/tmp/mysql.sock")) == nil)
    }

    // my_auth.c clears a failure no worse than TRUST | HOST on a 127.0.0.1 dial without a CA file, so a tunnel's
    // forward would sign in to any certificate.
    @Test("Through a tunnel a failed check is raised past Connector/C's loopback forgiveness; a direct dial is left alone")
    func tunnelRefusesTheLoopbackForgiveness() throws {
        let tunneled = try #require(mysql_init(nil))
        defer { mysql_close(tunneled) }
        let direct = try #require(mysql_init(nil))
        defer { mysql_close(direct) }
        let name = try #require(MariaDBTLSServerName("db.example.com"))
        MariaDBTLSMode.apply(.verifyCa, serverName: name, to: tunneled)
        MariaDBTLSMode.apply(.verifyCa, serverName: nil, to: direct)
        let forgiven = UInt8(MARIADB_TLS_VERIFY_HOST | MARIADB_TLS_VERIFY_TRUST)
        tunneled.pointee.net.tls_verify_status = UInt8(MARIADB_TLS_VERIFY_TRUST)
        direct.pointee.net.tls_verify_status = UInt8(MARIADB_TLS_VERIFY_TRUST)

        #expect(tablepro_mysql_refuse_on_tunnel(tunneled, 1) == 1)
        #expect(tablepro_mysql_refuse_on_tunnel(direct, 1) == 1)

        #expect(tunneled.pointee.net.tls_verify_status > forgiven)
        #expect(direct.pointee.net.tls_verify_status == UInt8(MARIADB_TLS_VERIFY_TRUST))
    }

    private static func serverName(on handle: UnsafeMutablePointer<MYSQL>) -> String? {
        tablepro_mysql_server_name(handle).map { String(cString: $0) }
    }

    private static func option(_ option: mysql_option, on handle: UnsafeMutablePointer<MYSQL>) -> Bool {
        var value: my_bool = 0
        mysql_get_option(handle, option, &value)
        return value != 0
    }

    private static func config(host: String, fields: [String: String]) -> DriverConnectionConfig {
        DriverConnectionConfig(
            host: host,
            port: 3_306,
            username: "app",
            password: "",
            database: "",
            ssl: SSLConfiguration(mode: .verifyIdentity),
            additionalFields: fields
        )
    }

    private func connection(port: Int, mode: SSLMode, cleartext: Bool) -> MariaDBPluginConnection {
        MariaDBPluginConnection(
            transport: .tcp(host: "127.0.0.1", port: UInt32(port)),
            user: "app",
            password: Self.secret,
            database: "",
            sslConfig: SSLConfiguration(mode: mode),
            enableCleartextPlugin: cleartext
        )
    }
}

// One session: a handshake without CLIENT_SSL, then a switch to mysql_clear_password (or to caching_sha2_password and
// its full authentication), then OK, and OK to every command after it.
final class PlaintextMySQLServer: @unchecked Sendable {
    struct SetupFailure: Error {}

    struct Session: Sendable {
        var received: [UInt8] = []
        var queries: [String] = []
        var sawLogin = false
        var loggedIn = false

        func sawInPlaintext(_ secret: String) -> Bool {
            let needle = Array(secret.utf8)
            guard received.count >= needle.count else { return false }
            return (0...(received.count - needle.count)).contains { start in
                received[start..<(start + needle.count)].elementsEqual(needle)
            }
        }
    }

    private static let okPacket: [UInt8] = [0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00]
    // ER_UNKNOWN_ERROR (1105), SQLSTATE HY000.
    private static let errorPacket: [UInt8] = [0xFF, 0x51, 0x04] + Array("#HY000refused".utf8)
    private static let switchToCleartext: [UInt8] = [0xFE] + Array("mysql_clear_password".utf8) + [0]
    private static let switchToSHA2: [UInt8] = [0xFE] + Array("caching_sha2_password".utf8) + [0]
        + Array("abcdefghijklmnopqrst".utf8) + [0]
    private static let sslRequestLength = 32

    let port: Int
    private let listener: Int32
    private let asksForCleartext: Bool
    private let asksForFullSHA2Auth: Bool
    private let connectionId: UInt8
    private let onQuery: @Sendable (String) -> Void
    private let refuses: @Sendable (String) -> Bool

    // `onQuery` runs before the statement is answered, while the client waits on it. A statement `refuses` matches is
    // answered with an error.
    init(
        asksForCleartext: Bool = true,
        asksForFullSHA2Auth: Bool = false,
        connectionId: UInt8 = 1,
        onQuery: @escaping @Sendable (String) -> Void = { _ in },
        refuses: @escaping @Sendable (String) -> Bool = { _ in false }
    ) throws {
        self.asksForCleartext = asksForCleartext
        self.asksForFullSHA2Auth = asksForFullSHA2Auth
        self.connectionId = connectionId
        self.onQuery = onQuery
        self.refuses = refuses
        let socketFD = socket(AF_INET, SOCK_STREAM, 0)
        guard socketFD >= 0 else { throw SetupFailure() }
        var option: Int32 = 1
        setsockopt(socketFD, SOL_SOCKET, SO_REUSEADDR, &option, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(socketFD, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        var boundAddress = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let named = withUnsafeMutablePointer(to: &boundAddress) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(socketFD, $0, &length) }
        }
        guard bound == 0, Darwin.listen(socketFD, 4) == 0, named == 0 else {
            Darwin.close(socketFD)
            throw SetupFailure()
        }
        listener = socketFD
        port = Int(boundAddress.sin_port.bigEndian)
    }

    func close() {
        Darwin.close(listener)
    }

    func serveOneSession() async -> Session {
        await serve(sessions: 1)[0]
    }

    func serve(sessions count: Int) async -> [Session] {
        await withCheckedContinuation { continuation in
            DispatchQueue(label: "com.TablePro.tests.plaintext-mysql").async {
                continuation.resume(returning: (0..<count).map { _ in self.runSession() })
            }
        }
    }

    private func runSession() -> Session {
        var session = Session()
        var pollFD = pollfd(fd: listener, events: Int16(POLLIN), revents: 0)
        guard poll(&pollFD, 1, 10_000) > 0 else { return session }
        let client = accept(listener, nil, nil)
        guard client >= 0 else { return session }
        defer { Darwin.close(client) }
        var noSignal: Int32 = 1
        setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size))

        guard send(handshake, sequence: 0, to: client), let login = readPacket(client, into: &session) else {
            return session
        }
        guard login.payload.count != Self.sslRequestLength else { return session }
        session.sawLogin = true
        if asksForFullSHA2Auth {
            // A client that thinks the session is secure answers the full-authentication request with the password.
            guard send(Self.switchToSHA2, sequence: login.sequence &+ 1, to: client),
                  let scramble = readPacket(client, into: &session),
                  send([0x01, 0x04], sequence: scramble.sequence &+ 1, to: client)
            else { return session }
            _ = readPacket(client, into: &session)
            return session
        }
        if asksForCleartext {
            guard send(Self.switchToCleartext, sequence: login.sequence &+ 1, to: client),
                  let answer = readPacket(client, into: &session),
                  send(Self.okPacket, sequence: answer.sequence &+ 1, to: client)
            else { return session }
        } else {
            guard send(Self.okPacket, sequence: login.sequence &+ 1, to: client) else { return session }
        }
        session.loggedIn = true
        while let command = readPacket(client, into: &session), command.payload.first != 0x01 {
            var answer = Self.okPacket
            // COM_QUERY, and COM_STMT_PREPARE, which carries its statement the same way.
            if command.payload.first == 0x03 || command.payload.first == 0x16 {
                let query = String(decoding: command.payload.dropFirst(), as: UTF8.self)
                session.queries.append(query)
                onQuery(query)
                if refuses(query) { answer = Self.errorPacket }
            }
            guard send(answer, sequence: command.sequence &+ 1, to: client) else { break }
        }
        return session
    }

    private var handshake: [UInt8] {
        // protocol 4.1, secure connection, plugin auth; no CLIENT_SSL
        let capabilities: UInt32 = 0x1 | 0x8 | 0x200 | 0x2000 | 0x8000 | 0x2_0000 | 0x8_0000
        var payload: [UInt8] = [10] + Array("8.0.36".utf8) + [0] + [connectionId, 0, 0, 0] + Array("abcdefgh".utf8) + [0]
        payload += [UInt8(capabilities & 0xFF), UInt8((capabilities >> 8) & 0xFF), 45, 0x02, 0x00]
        payload += [UInt8((capabilities >> 16) & 0xFF), UInt8((capabilities >> 24) & 0xFF), 21]
        payload += [UInt8](repeating: 0, count: 10) + Array("ijklmnopqrst".utf8) + [0]
        payload += Array("mysql_native_password".utf8) + [0]
        return payload
    }

    private func send(_ payload: [UInt8], sequence: UInt8, to socket: Int32) -> Bool {
        let length = payload.count
        let bytes = [UInt8(length & 0xFF), UInt8((length >> 8) & 0xFF), UInt8((length >> 16) & 0xFF), sequence] + payload
        return bytes.withUnsafeBytes { Darwin.send(socket, $0.baseAddress, $0.count, 0) } == bytes.count
    }

    private func readPacket(_ socket: Int32, into session: inout Session) -> (sequence: UInt8, payload: [UInt8])? {
        guard let header = receive(4, from: socket, into: &session) else { return nil }
        let length = Int(header[0]) | Int(header[1]) << 8 | Int(header[2]) << 16
        guard let payload = length == 0 ? [] : receive(length, from: socket, into: &session) else { return nil }
        return (header[3], payload)
    }

    private func receive(_ count: Int, from socket: Int32, into session: inout Session) -> [UInt8]? {
        var bytes: [UInt8] = []
        while bytes.count < count {
            var pollFD = pollfd(fd: socket, events: Int16(POLLIN), revents: 0)
            guard poll(&pollFD, 1, 10_000) > 0 else { return nil }
            var chunk = [UInt8](repeating: 0, count: count - bytes.count)
            let received = recv(socket, &chunk, chunk.count, 0)
            guard received > 0 else { return nil }
            bytes += chunk.prefix(received)
        }
        session.received += bytes
        return bytes
    }
}
