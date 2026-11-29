//
//  SharedRowSSHDialTests.swift
//  TableProTests
//

import Foundation
import os
@testable import TablePro
import TableProConnectionLibrary
@testable import TableProSSHConfig
import Testing

// Accepts each connection and closes it at once, so an SSH dial to it fails at the handshake instead of waiting out a
// deadline, and counts the dials it took.
private final class HangUpServer {
    let port: Int
    private let source: any DispatchSourceRead
    private let accepts: OSAllocatedUnfairLock<Int>

    init() throws {
        let descriptor = socket(AF_INET, SOCK_STREAM, 0)
        guard descriptor >= 0 else { throw POSIXError(.EMFILE) }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(descriptor, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        var assigned = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let named = withUnsafeMutablePointer(to: &assigned) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(descriptor, $0, &length) }
        }
        guard bound == 0, listen(descriptor, 4) == 0, named == 0 else {
            Darwin.close(descriptor)
            throw POSIXError(.EADDRNOTAVAIL)
        }
        port = Int(UInt16(bigEndian: assigned.sin_port))

        let accepts = OSAllocatedUnfairLock(initialState: 0)
        let source = DispatchSource.makeReadSource(fileDescriptor: descriptor, queue: DispatchQueue(label: "HangUpServer"))
        source.setEventHandler {
            let client = accept(descriptor, nil, nil)
            guard client >= 0 else { return }
            accepts.withLock { $0 += 1 }
            Darwin.close(client)
        }
        source.setCancelHandler { Darwin.close(descriptor) }
        self.accepts = accepts
        self.source = source
        source.resume()
    }

    var accepted: Int {
        accepts.withLock { $0 }
    }

    deinit {
        source.cancel()
    }
}

// A teammate's row, its SSH chain resolved through `sshConfig` alone: an alias only it names would reach none of these
// servers if the dial read this Mac's `~/.ssh/config` again.
@MainActor
private enum SharedRowDial {
    static let env = ResolverEnvironment(
        runShell: { _ in true },
        canonicalize: { host, _ in host },
        currentLocalUser: { "tester" },
        localHostname: { "Mac" }
    )

    static func row(_ ssh: SSHConfiguration, origin: ConnectionOrigin = .teamLibrary) -> DatabaseConnection {
        var connection = DatabaseConnection(name: "Orders", host: "db.team.example", port: 5_432, type: .postgresql)
        connection.sshTunnelMode = .inline(ssh)
        connection.origin = origin
        return connection
    }

    static func approvedChain(_ connection: DatabaseConnection, sshConfig: String) -> ResolvedSSHChain {
        ResolvedSSHChain(
            config: SSHProfileStorage.shared.refreshingLinkedProfile(connection).resolvedSSHConfig,
            document: SSHConfigParser.parseDocumentContent(sshConfig),
            env: env
        )
    }

    static func dial(_ connection: DatabaseConnection, approved: ResolvedSSHChain?) async throws -> DatabaseConnection {
        try await DatabaseManager.shared.buildEffectiveConnection(
            for: connection,
            approvedSSHChain: approved,
            deadline: ConnectionDeadline(configuredSeconds: 10)
        )
    }
}

@MainActor
struct SharedRowSSHDialTests {
    @Test("A team row's tunnel dials the server its approved chain resolved, not ~/.ssh/config read again")
    func dialsTheApprovedServer() async throws {
        let server = try HangUpServer()
        let alias = "approved-\(UUID().uuidString)"
        let connection = SharedRowDial.row(SSHConfiguration(enabled: true, host: alias, authMethod: .sshAgent))
        let approved = SharedRowDial.approvedChain(
            connection,
            sshConfig: "Host \(alias)\n  HostName 127.0.0.1\n  Port \(server.port)\n  User ops\n"
        )

        await #expect(throws: (any Error).self) { try await SharedRowDial.dial(connection, approved: approved) }

        #expect(server.accepted == 1)
    }

    @Test("A team row's tunnel dials the first hop of the ProxyJump chain its approval resolved")
    func dialsTheApprovedProxyJump() async throws {
        let server = try HangUpServer()
        let alias = "approved-\(UUID().uuidString)"
        let connection = SharedRowDial.row(SSHConfiguration(enabled: true, host: alias, authMethod: .sshAgent))
        let approved = SharedRowDial.approvedChain(connection, sshConfig: """
        Host \(alias)
          HostName 10.0.0.9
          User ops
          ProxyJump gate-\(alias)
        Host gate-\(alias)
          HostName 127.0.0.1
          Port \(server.port)
          User jump
        """)

        await #expect(throws: (any Error).self) { try await SharedRowDial.dial(connection, approved: approved) }

        #expect(try approved.resolution.get().jumps.map { $0.target.port } == [server.port])
        #expect(server.accepted == 1)
    }

    @Test("A team row's form jump host is dialed where its approved chain resolved it")
    func dialsTheApprovedFormJumpHost() async throws {
        let server = try HangUpServer()
        let alias = "approved-\(UUID().uuidString)"
        var ssh = SSHConfiguration(enabled: true, host: "10.0.0.9", username: "ops", authMethod: .sshAgent)
        ssh.jumpHosts = [SSHJumpHost(host: "gate-\(alias)", authMethod: .sshAgent)]
        let connection = SharedRowDial.row(ssh)
        let approved = SharedRowDial.approvedChain(
            connection,
            sshConfig: "Host gate-\(alias)\n  HostName 127.0.0.1\n  Port \(server.port)\n  User jump\n"
        )

        await #expect(throws: (any Error).self) { try await SharedRowDial.dial(connection, approved: approved) }

        #expect(server.accepted == 1)
    }

    @Test("Two reads of an unchanged ProxyJump chain are the same chain, and a moved hop is not")
    func unchangedProxyJumpReadsAsTheSameChain() {
        let connection = SharedRowDial.row(SSHConfiguration(enabled: true, host: "db", authMethod: .sshAgent))
        let config = "Host db\n  User ops\n  ProxyJump gate\nHost gate\n  HostName 127.0.0.1\n  User jump\n"

        let first = SharedRowDial.approvedChain(connection, sshConfig: config)
        let second = SharedRowDial.approvedChain(connection, sshConfig: config)
        let moved = SharedRowDial.approvedChain(
            connection,
            sshConfig: config.replacingOccurrences(of: "127.0.0.1", with: "10.0.0.2")
        )

        #expect(first == second)
        #expect(first != moved)
    }

    @Test("A team row with no approved chain is refused before anything dials")
    func unapprovedChainDialsNothing() async throws {
        let server = try HangUpServer()
        let connection = SharedRowDial.row(
            SSHConfiguration(enabled: true, host: "127.0.0.1", port: server.port, username: "ops")
        )

        await #expect(throws: LocalCredentialConsentError.needsPerson) {
            try await SharedRowDial.dial(connection, approved: nil)
        }

        #expect(server.accepted == 0)
    }

    @Test("A row of this Mac's own needs no approved chain and dials its server")
    func ownRowDialsAsBefore() async throws {
        let server = try HangUpServer()
        let connection = SharedRowDial.row(
            SSHConfiguration(enabled: true, host: "127.0.0.1", port: server.port, username: "ops", authMethod: .sshAgent),
            origin: .thisMac
        )

        await #expect(throws: (any Error).self) { try await SharedRowDial.dial(connection, approved: nil) }

        #expect(server.accepted == 1)
    }
}

@MainActor
private final class QuestionLog {
    private(set) var uses: [[String]] = []

    func ask(_ question: LocalCredentialQuestion) -> ConsentAnswer {
        uses.append(question.uses)
        return .approved
    }
}

extension GlobalStateSuites {
    // Writes the shared SSH profile store across suspensions.
    @MainActor
    struct SharedRowSSHProfileTests {
        private func linkedRow(_ profile: SSHProfile) -> DatabaseConnection {
            var connection = SharedRowDial.row(profile.toSSHConfiguration())
            connection.sshTunnelMode = .profile(id: profile.id, snapshot: profile.toSSHConfiguration())
            return connection
        }

        @Test("An SSH profile edited after the approval is refused, so its secrets never reach the new server")
        func editedProfileDialsNothing() async throws {
            let approvedServer = try HangUpServer()
            let editedServer = try HangUpServer()
            let profiles = SSHProfileStorage.shared
            let saved = profiles.loadProfiles()
            defer { profiles.saveProfilesWithoutSync(saved) }
            var profile = SSHProfile(
                name: "Jump",
                host: "127.0.0.1",
                port: approvedServer.port,
                username: "ops",
                authMethod: .sshAgent
            )
            #expect(profiles.saveProfilesWithoutSync(saved + [profile]))
            let connection = linkedRow(profile)
            let approved = SharedRowDial.approvedChain(connection, sshConfig: "")

            await #expect(throws: (any Error).self) { try await SharedRowDial.dial(connection, approved: approved) }
            profile.port = editedServer.port
            #expect(profiles.saveProfilesWithoutSync(saved + [profile]))
            await #expect(throws: LocalCredentialConsentError.needsPerson) {
                try await SharedRowDial.dial(connection, approved: approved)
            }

            #expect(approvedServer.accepted == 1)
            #expect(editedServer.accepted == 0)
        }

        @Test("A password profile whose alias ~/.ssh/config moves to another server asks again")
        func passwordProfileAliasMoveAsksAgain() async throws {
            let profiles = SSHProfileStorage.shared
            let saved = profiles.loadProfiles()
            defer { profiles.saveProfilesWithoutSync(saved) }
            let profile = SSHProfile(name: "Jump", host: "gate", username: "ops", authMethod: .password)
            #expect(profiles.saveProfilesWithoutSync(saved + [profile]))
            let connection = linkedRow(profile)
            let suite = try EphemeralDefaults()
            let store = ConnectionApprovalStore(kind: .localCredentials, defaults: suite.defaults, savedConnections: { [] })
            let log = QuestionLog()
            func consent(_ hostName: String) -> LocalCredentialConsent {
                LocalCredentialConsent(
                    approvals: store,
                    ask: { log.ask($0) },
                    sshDocument: { SSHConfigParser.parseDocumentContent("Host gate\n  HostName \(hostName)\n") }
                )
            }

            try await consent("a.example").check(connection, trigger: .request)
            try await consent("a.example").check(connection, trigger: .request)
            try await consent("b.example").check(connection, trigger: .request)

            #expect(log.uses == [["SSH Profile: Jump, a.example:22"], ["SSH Profile: Jump, b.example:22"]])
        }
    }
}
