//
//  DatabaseConnectionSameRecordTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import TableProSSHConfig
import Testing

@testable import TablePro

struct DatabaseConnectionSameRecordTests {
    @Test("Records that differ only in how a tunnel or TLS file is spelled are not the same record")
    func otherSpellingOfATunnelOrTLSFileIsAnotherRecord() {
        var record = DatabaseConnection(name: "Prod")
        record.sshConfig.privateKeyPath = "/keys/caf\u{E9}"
        record.sshConfig.jumpHosts = [SSHJumpHost(host: "bastion", authMethod: .privateKey, privateKeyPath: "/keys/caf\u{E9}")]
        record.sslConfig.clientKeyPath = "/certs/caf\u{E9}.key"
        var key = record
        key.sshConfig.privateKeyPath = "/keys/cafe\u{301}"
        var jumpKey = record
        jumpKey.sshConfig.jumpHosts[0].privateKeyPath = "/keys/cafe\u{301}"
        var clientKey = record
        clientKey.sslConfig.clientKeyPath = "/certs/cafe\u{301}.key"

        #expect(record.isSameRecord(as: record))
        var tunnelRecord = record
        tunnelRecord.tunnelCommandMode = .inline(TunnelCommandConfiguration(method: .custom, command: "/bin/caf\u{E9} --port 5432"))
        var tunnelCommand = tunnelRecord
        tunnelCommand.tunnelCommandMode = .inline(TunnelCommandConfiguration(method: .custom, command: "/bin/cafe\u{301} --port 5432"))
        #expect(!tunnelCommand.isSameRecord(as: tunnelRecord), "a custom tunnel runs the first word of its command")

        for other in [key, jumpKey, clientKey] {
            #expect(other == record)
            #expect(!other.isSameRecord(as: record))
        }
    }
}
