import Foundation
import TableProDatabase
import TableProFFI
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

struct OracleSSLMappingTests {
    // What the core dials with, from the mode the app hands the driver.
    private func tls(_ ssl: DriverSSLConfiguration, serverName: String? = nil) throws -> TlsSettings {
        try OracleEngineSettings.tls(for: ssl.pluginConfiguration, serverName: serverName)
    }

    private func options(_ config: DriverConnectionConfig) throws -> EngineOptions {
        try OracleEngineSettings.options(for: config, clientVersion: "1")
    }

    private func pluginConfig(
        for connection: DatabaseConnection,
        preTunnelHost: String? = nil
    ) throws -> DriverConnectionConfig {
        let driver = try IOSDriverFactory().createDriver(for: connection, password: nil, preTunnelHost: preTunnelHost)
        let backed = try #require(driver as? OracleBackedDriver)
        return try #require(backed.plugin as? OracleEngineDriver).config
    }

    @Test("Every SSL mode maps to the matching TLS mode")
    func modesMap() throws {
        #expect(try tls(DriverSSLConfiguration(mode: .disable)).mode == .disable)
        #expect(try tls(DriverSSLConfiguration(mode: .require)).mode == .require)
        #expect(try tls(DriverSSLConfiguration(mode: .verifyFull)).mode == .verifyFull)
    }

    @Test("A Mac Preferred dials plain TCP as the Mac does, and Required still dials TCPS")
    func preferredDialsPlainTCP() throws {
        #expect(try tls(DriverSSLConfiguration(mode: .require, isPreferred: true)).mode == .disable)
        #expect(try tls(DriverSSLConfiguration(mode: .require)).mode == .require)
    }

    @Test("The driver opens a synced Mac Preferred in plain TCP")
    func driverReadsPreferred() throws {
        let config = try pluginConfig(for: DatabaseConnection(
            type: .oracle,
            host: "db.example.com",
            port: 1_521,
            sslEnabled: true,
            sslConfiguration: TableProModels.SSLConfiguration(mode: .require, isMacPreferred: true)
        ))
        #expect(try options(config).tls.mode == .disable)
    }

    @Test("Behind a tunnel the saved host is dialed through the tunnel's port, and otherwise there is no tunnel")
    func factoryPassesThePreTunnelHost() throws {
        let connection = DatabaseConnection(
            type: .oracle,
            host: "127.0.0.1",
            port: 49_152,
            sslEnabled: true,
            sslConfiguration: TableProModels.SSLConfiguration(mode: .verifyFull)
        )

        let tunneled = try options(try pluginConfig(for: connection, preTunnelHost: "db.example.com"))
        let direct = try options(try pluginConfig(for: connection))

        #expect(tunneled.host == "db.example.com")
        #expect(tunneled.tunnelPort == 49_152)
        #expect(tunneled.tls.serverName == "db.example.com")
        #expect(direct.host == "127.0.0.1")
        #expect(direct.tunnelPort == nil)
        #expect(direct.tls.serverName == nil)
    }

    @Test("A certificate file this device can't read is named")
    func unreadableCertificateIsNamed() {
        let configuration = TableProModels.SSLConfiguration(
            mode: .verifyFull,
            caCertificatePath: "/certs/ca.pem",
            clientCertificatePath: "/certs/client.pem",
            clientKeyPath: "/certs/client.key"
        )
        #expect(throws: OracleEngineError(.certificateUnavailable(.certificateAuthority, path: "/certs/ca.pem"))) {
            try tls(DriverSSLConfiguration(sslEnabled: true, configuration: configuration))
        }
    }

    @Test("Empty stored paths are absent rather than empty strings")
    func emptyPathsBecomeNil() throws {
        let configuration = TableProModels.SSLConfiguration(mode: .verifyFull, caCertificatePath: "")
        #expect(try tls(DriverSSLConfiguration(sslEnabled: true, configuration: configuration)).caFile == nil)
    }

    @Test("A stored Verify CA connection with no CA is refused before it connects")
    func verifyCaWithoutCertificateIsRefused() {
        #expect(throws: OracleEngineError(.certificateAuthorityRequired)) {
            try tls(DriverSSLConfiguration(mode: .verifyCa))
        }
    }

    @Test("The refusal points at Verify Identity, which works on this device without a CA")
    func refusalPointsAtVerifyIdentity() async throws {
        let driver = try IOSDriverFactory().createDriver(
            for: DatabaseConnection(
                type: .oracle,
                host: "127.0.0.1",
                port: 1_521,
                sslEnabled: true,
                sslConfiguration: TableProModels.SSLConfiguration(mode: .verifyCa)
            ),
            password: nil
        )

        let error = await #expect(throws: DatabaseError.self) { try await driver.connect() }

        let message = error?.localizedDescription
        #expect(message == DriverSSLConfiguration.oracleVerifyCaUnavailableMessage)
        #expect(message?.contains("Verify Identity") == true)
        #expect(message?.contains("Network") == false)
    }

    @Test("Verify Identity with no CA is not refused")
    func verifyIdentityWithoutCertificateIsNotRefused() throws {
        #expect(try tls(DriverSSLConfiguration(mode: .verifyFull)).caFile == nil)
    }

    @Test("A connection with no SSL configuration carries no certificate paths")
    func legacyBoolCarriesNoPaths() throws {
        let tls = try tls(DriverSSLConfiguration(sslEnabled: true, configuration: nil))
        #expect(tls.mode == .require)
        #expect(tls.caFile == nil)
        #expect(tls.clientCertificate == nil)
        #expect(tls.clientKey == nil)
    }
}
