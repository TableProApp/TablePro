//
//  DialedSecrets.swift
//  TablePro
//

import Foundation
import os
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig

// The secrets TablePro Sync landed in the Keychain or took out of it, by the connection or profile they belong to. Told
// from the core's threads before the Keychain changes, so a read that could see the change also sees the landing.
nonisolated final class SecretLandings: Sendable {
    static let shared = SecretLandings()

    private struct State {
        var sequence: UInt64 = 0
        var latest: [UUID: UInt64] = [:]
    }

    private let state = OSAllocatedUnfairLock(initialState: State())

    var sequence: UInt64 {
        state.withLock { $0.sequence }
    }

    func landing(_ parent: UUID) {
        state.withLock { state in
            state.sequence += 1
            state.latest[parent] = state.sequence
        }
    }

    // 0 when none of them had a landing.
    func latest(_ parents: [UUID]) -> UInt64 {
        state.withLock { state in
            parents.compactMap { state.latest[$0] }.max() ?? 0
        }
    }
}

// A stored secret goes only where the connect dials (core ADR 0114, A pulled destination does not take a stored
// secret). A pull takes a moved connection's secrets out before its record lands and lands the new ones after it, but
// this Mac reads the core's file back only after the pass, and a session redials what it first dialed. So a secret of
// the connection or its profiles that landed since the library was read sends the library to be read again first, and
// a secret reads as missing when the dial started from a connection that points elsewhere than the library, or when
// either changed during the read.
@MainActor
enum DialedSecrets {
    // The saved connection a dial started from: the one a connect was asked for, or the one a session dialed.
    @TaskLocal static var source: DatabaseConnection?

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "DialedSecrets")

    static func read(
        _ reads: [DeferredSecretRead],
        for connectionId: UUID,
        storage: ConnectionStorage = .shared
    ) async -> [String: String] {
        guard !reads.isEmpty else { return [:] }
        // A Team Library row, or one Test Connection tries before it is saved: no synced secret is stored for it.
        guard var stored = storage.loadConnection(id: connectionId) else {
            return await DeferredSecretRead.run(reads)
        }
        let library = storage.library
        let landings = library.secretLandings
        if landings.latest(parents(of: stored)) > library.landingsRead {
            storage.readCoreWrites()
            guard let current = storage.loadConnection(id: connectionId) else { return [:] }
            stored = current
        }
        let owners = parents(of: stored)
        let landed = landings.latest(owners)
        // Both through the SSH profile as it stands, which is where the dial goes; a session's pinned route refuses a
        // profile that moved under it.
        let profiles = SSHProfileStorage(connectionStorage: storage)
        let destination = Destination(profiles.refreshingLinkedProfile(stored))
        let dialed = source.flatMap { $0.id == connectionId ? $0 : nil } ?? stored
        guard landed <= library.landingsRead, Destination(profiles.refreshingLinkedProfile(dialed)) == destination else {
            logger.info("A stored secret was not read: the connection points elsewhere than this connect dials")
            return [:]
        }
        let found = await DeferredSecretRead.run(reads)
        // Only this connection and its profiles count: a write to another record during the read changes nothing here.
        guard landings.latest(owners) == landed,
              let after = storage.loadConnection(id: connectionId),
              parents(of: after) == owners,
              Destination(profiles.refreshingLinkedProfile(after)) == destination
        else {
            logger.info("A stored secret was dropped: the connection or a secret of it changed while it was read")
            return [:]
        }
        return found
    }

    private static func parents(of connection: DatabaseConnection) -> [UUID] {
        var parents = [connection.id]
        if case .profile(let id, _) = connection.sshTunnelMode {
            parents.append(id)
        }
        if let id = connection.credentialMode.profileId {
            parents.append(id)
        }
        return parents
    }

    // What core ADR 0056 seals a connection's secrets for, as this Mac dials it. A linked profile counts by its id: the
    // profile's own landings stand for its servers and username. Left out: the database a session moved to, which it
    // writes into its copy, and the settings only this Mac reads.
    private struct Destination: Equatable {
        let route: ConnectionDestination
        let username: String
        let tls: [String]
        let sshAccounts: [String]
        let sshProfile: UUID?
        let credentialProfile: UUID?

        init(_ connection: DatabaseConnection) {
            var routed = connection
            routed.commitMode = .automatic
            route = routed.destination
            credentialProfile = connection.credentialMode.profileId
            username = credentialProfile == nil ? connection.username : ""
            tls = [
                connection.sslConfig.mode.rawValue,
                connection.sslConfig.caCertificatePath,
                connection.sslConfig.clientCertificatePath,
            ]
            let ssh = connection.resolvedSSHConfig
            sshAccounts = ssh.enabled
                ? [ssh.username, ssh.privateKeyPath] + ssh.jumpHosts.flatMap { [$0.username, $0.privateKeyPath] }
                : []
            if case .profile(let id, _) = connection.sshTunnelMode {
                sshProfile = id
            } else {
                sshProfile = nil
            }
        }
    }
}
