//
//  ResolvedSSHChainTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
@testable import TableProSSHConfig
import TableProTestSupport
import Testing

struct ResolvedSSHChainTests {
    @Test("Match exec waits for the login shell and finds a helper only its PATH holds")
    func matchExecRunsWithShellPath() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("match-exec-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let helper = folder.appendingPathComponent("tablepro-on-office-network")
        try Data("#!/bin/sh\nexit 0\n".utf8).write(to: helper)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: helper.path)
        let document = SSHConfigParser.parseDocumentContent(
            """
            Match exec "tablepro-on-office-network"
                HostName office.example
            """
        )
        let tools = PendingToolEnvironment(path: folder.path + ":/usr/bin:/bin")
        let config = SSHConfiguration(enabled: true, host: "bastion", port: 22, username: "tester")

        let resolving = Task { await ResolvedSSHChain.resolving(config, document: document, tools: tools) }
        await tools.gate.arrived(1)
        await tools.gate.open()
        let chain = await resolving.value

        #expect(try chain.resolution.get().firstHop.host == "office.example")
    }
}
