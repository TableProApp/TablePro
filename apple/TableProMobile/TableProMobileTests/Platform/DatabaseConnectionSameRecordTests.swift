import Foundation
@testable import TableProMobile
import TableProModels
import Testing

struct DatabaseConnectionSameRecordTests {
    @Test("records that differ only in how a tunnel or TLS file is spelled are not the same record")
    func otherSpellingOfATunnelOrTLSFileIsAnotherRecord() {
        var record = DatabaseConnection(name: "Prod", type: .postgresql, host: "db.example.com")
        record.sshConfiguration = SSHConfiguration(
            host: "bastion",
            authMethod: .privateKey,
            privateKeyPath: "/keys/caf\u{E9}",
            jumpHosts: [SSHJumpHost(host: "edge", macAuthMethod: .privateKey, macPrivateKeyPath: "/keys/caf\u{E9}")]
        )
        record.sslConfiguration = SSLConfiguration(mode: .verifyCa, caCertificatePath: "/certs/caf\u{E9}.pem")
        var key = record
        key.sshConfiguration?.privateKeyPath = "/keys/cafe\u{301}"
        var jumpKey = record
        jumpKey.sshConfiguration?.jumpHosts[0].macPrivateKeyPath = "/keys/cafe\u{301}"
        var certificate = record
        certificate.sslConfiguration?.caCertificatePath = "/certs/cafe\u{301}.pem"

        #expect(record.isSameRecord(as: record))
        for other in [key, jumpKey, certificate] {
            #expect(other == record)
            #expect(!other.isSameRecord(as: record))
        }
    }
}
