import Foundation
import TableProPluginKit
import Testing

struct DriverConnectionConfigOpenForwardTests {
    @Test("A config the host builds without a forward-capable tunnel offers no forward")
    func noForwardByDefault() {
        let config = DriverConnectionConfig(
            host: "db.example.com",
            port: 1_521,
            username: "scott",
            password: "tiger",
            database: "orcl",
            refreshPassword: nil
        )
        #expect(config.openForward == nil)
    }

    @Test("The host's forward opener reaches the driver as given")
    func forwardOpenerReachesTheDriver() async throws {
        let config = DriverConnectionConfig(
            host: "127.0.0.1",
            port: 60_001,
            username: "scott",
            password: "tiger",
            database: "orcl",
            openForward: { host, port in
                #expect(host == "node2.example.com")
                #expect(port == 1_531)
                return PluginForwardedEndpoint(host: "127.0.0.1", port: 60_002)
            }
        )
        let open = try #require(config.openForward)

        #expect(try await open("node2.example.com", 1_531) == PluginForwardedEndpoint(host: "127.0.0.1", port: 60_002))
    }
}
