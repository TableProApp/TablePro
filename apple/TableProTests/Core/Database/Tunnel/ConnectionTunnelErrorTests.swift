import Foundation
@testable import TablePro
import TableProSSHConfig
import Testing

struct ConnectionTunnelErrorTests {
    private func mongo(host: String, useSrv: Bool = false, tunneled: Bool) -> DatabaseConnection {
        var ssh = SSHConfiguration()
        ssh.enabled = tunneled
        ssh.host = "bastion.example.com"
        return DatabaseConnection(
            name: "Atlas", host: host, port: 27_017, type: .mongodb, sshConfig: ssh, mongoUseSrv: useSrv
        )
    }

    @Test("An SRV MongoDB connection through a tunnel is refused, since its servers are dialed around it")
    func srvBehindTunnelIsRefused() {
        #expect(ConnectionTunnelError.refusal(for: mongo(host: "cluster0.ab1cd.mongodb.net", tunneled: true))
            == .srvLookupBehindTunnel)
        #expect(ConnectionTunnelError.refusal(for: mongo(host: "db.internal", useSrv: true, tunneled: true))
            == .srvLookupBehindTunnel)
    }

    @Test("SRV without a tunnel, and a plain host list through one, still connect")
    func otherShapesConnect() {
        #expect(ConnectionTunnelError.refusal(for: mongo(host: "cluster0.ab1cd.mongodb.net", tunneled: false)) == nil)
        #expect(ConnectionTunnelError.refusal(for: mongo(host: "db.internal", tunneled: true)) == nil)
    }

    private func sqlServer(port: Int, configure: (inout DatabaseConnection) -> Void = { _ in }) -> DatabaseConnection {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "bastion.example.com"
        var connection = DatabaseConnection(
            name: "Sales", host: "sql01\\SALES", port: port, type: .mssql, sshConfig: ssh
        )
        configure(&connection)
        return connection
    }

    @Test("A named instance through a tunnel needs its port, and then the tunnel forwards to the host alone")
    func namedInstanceBehindTunnelNeedsItsPort() {
        #expect(ConnectionTunnelError.refusal(for: sqlServer(port: 1_433)) == .instancePortUnknownBehindTunnel)

        let given = sqlServer(port: 51_433)
        #expect(ConnectionTunnelError.refusal(for: given) == nil)
        #expect(given.tunnelForwardEndpoint.host == "sql01")
        #expect(given.tunnelForwardEndpoint.port == 51_433)

        let direct = DatabaseConnection(name: "Sales", host: "sql01\\SALES", port: 1_433, type: .mssql)
        #expect(ConnectionTunnelError.refusal(for: direct) == nil)
        let plain = sqlServer(port: 1_433) { $0.host = "sql01" }
        #expect(ConnectionTunnelError.refusal(for: plain) == nil)
    }
}
