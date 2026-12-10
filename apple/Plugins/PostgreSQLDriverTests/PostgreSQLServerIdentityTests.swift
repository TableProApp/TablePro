import Foundation
import TableProPluginKit
import Testing

struct PostgreSQLServerIdentityTests {
    @Test("A packaged server reads as its release, and what it reported stays whole")
    func packagedServer() {
        let identity = PostgreSQLPluginDriver.identity(
            serverVersionSetting: "16.4 (Debian 16.4-1.pgdg120+1)",
            serverVersion: "16.4"
        )
        #expect(identity == PluginServerIdentity(
            product: "PostgreSQL",
            version: "16.4",
            report: "16.4 (Debian 16.4-1.pgdg120+1)"
        ))
    }

    @Test("A release with nothing after it has no separate report")
    func plainRelease() {
        let identity = PostgreSQLPluginDriver.identity(serverVersionSetting: "17.2", serverVersion: "17.2")
        #expect(identity == PluginServerIdentity(product: "PostgreSQL", version: "17.2"))
    }

    @Test("A beta keeps its own name, which the numeric release reads as 18.0")
    func betaRelease() {
        let identity = PostgreSQLPluginDriver.identity(serverVersionSetting: "18beta1", serverVersion: "18.0")
        #expect(identity?.version == "18beta1")
    }

    @Test("Without the startup report, the numeric release is the version")
    func numericFallback() {
        let identity = PostgreSQLPluginDriver.identity(serverVersionSetting: nil, serverVersion: "17.2")
        #expect(identity == PluginServerIdentity(product: "PostgreSQL", version: "17.2"))
        #expect(PostgreSQLPluginDriver.identity(serverVersionSetting: nil, serverVersion: nil) == nil)
    }

    @Test("A connected driver names the server_version the server reported at startup, and none once disconnected")
    func connectedDriver() async throws {
        let server = try LibPQScriptedServer()
        defer { server.close() }
        server.start()
        let driver = PostgreSQLPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: server.port, username: "postgres", password: "", database: "postgres"
        ))
        #expect(driver.serverIdentity == nil)

        try await driver.connect()
        let identity = driver.serverIdentity
        driver.disconnect()

        #expect(identity == PluginServerIdentity(product: "PostgreSQL", version: "17.4", kind: .server))
        #expect(driver.serverIdentity == nil)
    }
}
