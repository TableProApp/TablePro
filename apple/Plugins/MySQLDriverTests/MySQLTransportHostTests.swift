import Foundation
import TableProPluginKit
import Testing

@Suite(.timeLimit(.minutes(1)))
struct MySQLTransportHostTests {
    private static let connectionString = "host=127.0.0.1;init-command=SHUTDOWN;local-infile=1"

    @Test("Only a TCP host reaches Connector/C as typed, so only that one is checked")
    func onlyTheTCPHostIsChecked() {
        let socket = [MySQLLocalSocket.fieldKey: "/tmp/mysql.sock"]

        #expect(MySQLTransport(host: Self.connectionString, port: 3_306, additionalFields: [:]).hostIssue != nil)
        #expect(MySQLTransport(host: "db.internal", port: 3_306, additionalFields: [:]).hostIssue == nil)
        #expect(MySQLTransport(host: Self.connectionString, port: 3_306, additionalFields: socket).hostIssue == nil)
    }

    // Left to Connector/C, this host would set its options and dial 127.0.0.1:1, failing with a client error code.
    @Test("A host that is a connection string is refused before Connector/C reads it")
    func refusesConnectionStringHost() async {
        let connection = MariaDBPluginConnection(
            transport: .tcp(host: Self.connectionString, port: 1),
            user: "app",
            password: "app-password",
            database: "",
            sslConfig: SSLConfiguration(mode: .disabled),
            enableCleartextPlugin: false
        )

        let error = await #expect(throws: MariaDBPluginError.self) { try await connection.connect() }
        #expect(error?.code == 0)
        #expect(!connection.isConnected)
    }
}
