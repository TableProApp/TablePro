import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

struct OracleEngineSettingsTests {
    private func config(
        ssl: SSLConfiguration = SSLConfiguration(),
        fields: [String: String] = [:]
    ) -> DriverConnectionConfig {
        DriverConnectionConfig(
            host: "db.example.com", port: 1_521, username: "hr", password: "secret", database: "ORCL",
            ssl: ssl, additionalFields: fields
        )
    }

    private func options(_ config: DriverConnectionConfig) throws -> EngineOptions {
        try OracleEngineSettings.options(for: config, clientVersion: "1.2")
    }

    @Test("A connection with no Oracle fields signs in to its database as a service, with a normal role")
    func defaults() throws {
        let options = try options(config())

        #expect(options.driverId == "oracle")
        #expect(options.host == "db.example.com")
        #expect(options.port == 1_521)
        #expect(options.tunnelPort == nil)
        #expect(options.database == "ORCL")
        #expect(options.oracle == OracleLoginRecord(namesSid: false, role: .normal, encryption: .accepted))
        #expect(options.connectTimeoutMs == 30_000)
        #expect(options.tls.mode == .disable)
    }

    @Test("Every stored field reaches the login")
    func storedFields() throws {
        let options = try options(config(fields: [
            "oracleConnectionType": "sid",
            "oracleSID": "XE",
            "oracleServiceName": "ignored",
            "oracleRole": "sysdba",
            "oracleNetworkEncryption": "required",
            "connectTimeoutSeconds": "12",
        ]))

        #expect(options.database == "XE")
        #expect(options.oracle == OracleLoginRecord(namesSid: true, role: .sysDba, encryption: .required))
        #expect(options.connectTimeoutMs == 12_000)
    }

    @Test("A tunnel is dialed by its own port, and the server keeps its real address")
    func tunnel() throws {
        var tunnelled = config(
            ssl: SSLConfiguration(mode: .required),
            fields: ["preTunnelHost": "db.example.com", "preTunnelPort": "2484"]
        )
        tunnelled = DriverConnectionConfig(
            host: "127.0.0.1", port: 60_001, username: "hr", password: "", database: "ORCL",
            ssl: tunnelled.ssl, additionalFields: tunnelled.additionalFields
        )

        let options = try options(tunnelled)

        #expect(options.host == "db.example.com")
        #expect(options.port == 2_484)
        #expect(options.tunnelPort == 60_001)
        #expect(options.tls.serverName == "db.example.com")
    }

    @Test("Preferred stays in plain TCP, and the other modes keep their meaning")
    func sslModes() {
        let modes: [SSLMode] = [.disabled, .preferred, .required, .verifyCa, .verifyIdentity]
        #expect(modes.map(OracleEngineSettings.tlsMode) == [.disable, .disable, .require, .verifyCa, .verifyFull])
    }

    @Test("Verify CA with no certificate is refused before anything is dialed")
    func verifyCANeedsACertificate() {
        #expect(throws: OracleEngineError(.certificateAuthorityRequired)) {
            try options(config(ssl: SSLConfiguration(mode: .verifyCa)))
        }
    }

    @Test("A certificate file that is not on this device is named")
    func missingClientKey() {
        let ssl = SSLConfiguration(mode: .required, clientKeyPath: "/nowhere/client.key")
        #expect(throws: OracleEngineError(.certificateUnavailable(.clientKey, path: "/nowhere/client.key"))) {
            try options(config(ssl: ssl))
        }
    }
}
