//
//  DeeplinkImportSheetTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProImport
import TableProSSHConfig
import Testing

@MainActor
struct DeeplinkImportSheetTests {
    // Older iOS builds wrote the case name, and the file and link formats carry the stored value.
    @Test("A link's SSH rows use the editor's labels and its name for the method", arguments: ["SSH Agent", "sshAgent"])
    func sshRowsReadAsTheEditor(stored: String) {
        let ssh = ExportableSSHConfig(
            enabled: true,
            host: "bastion.example.com",
            port: 22,
            username: "deploy",
            authMethod: stored,
            privateKeyPath: "",
            agentSocketPath: "",
            jumpHosts: nil,
            totpMode: nil,
            totpAlgorithm: nil,
            totpDigits: nil,
            totpPeriod: nil
        )

        let rows = DeeplinkImportSheet.sshRows(ssh)

        #expect(rows.map(\.label) == [
            String(localized: "Host"), String(localized: "Username"), String(localized: "Authentication")
        ])
        #expect(rows.map(\.value) == ["bastion.example.com", "deploy", SSHAuthMethod.sshAgent.displayName])
    }
}
