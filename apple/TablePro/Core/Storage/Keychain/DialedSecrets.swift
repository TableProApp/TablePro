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
// a secret reads as missing when the dial points elsewhere than the library, before or after the read, or when one
// landed during it.
@MainActor
enum DialedSecrets {
    // The saved connection a dial started from, with its SSH profile as the dial took it: the one a connect was asked
    // for, or the one a session dialed.
    @TaskLocal static var source: DatabaseConnection?

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "DialedSecrets")

    // `connection` is the one the read is for, which a tunnel may have rewritten; only its id and profiles are read.
    static func read(
        _ reads: [DeferredSecretRead],
        for connection: DatabaseConnection,
        storage: ConnectionStorage = .shared
    ) async -> [String: String] {
        guard !reads.isEmpty else { return [:] }
        let library = storage.library
        let landings = library.secretLandings
        let target = Target(connection, source: source, storage: storage)
        let dialed = target.dialed()
        guard var current = target.current() else { return [:] }
        if landings.latest(current.owners) > library.landingsRead {
            storage.readCoreWrites()
            guard let reread = target.current() else { return [:] }
            current = reread
        }
        let landed = landings.latest(current.owners)
        guard landed <= library.landingsRead, current.destination == dialed else {
            logger.info("A stored secret was not read: the connection points elsewhere than this connect dials")
            return [:]
        }
        let found = await DeferredSecretRead.run(reads)
        // Only this connection and its profiles count: a write to another record during the read changes nothing here.
        guard let after = target.current(),
              after.owners == current.owners,
              after.destination == dialed,
              landings.latest(after.owners) == landed
        else {
            logger.info("A stored secret was dropped: the connection or a secret of it changed while it was read")
            return [:]
        }
        return found
    }

    // For a read that cannot wait, made on the main actor, so nothing changes during it: whether `connection`, or the
    // dial's source, points where the library does, with nothing landed for it that the library has not read.
    static func storedSecretsGo(to connection: DatabaseConnection, storage: ConnectionStorage = .shared) -> Bool {
        let target = Target(connection, source: source, storage: storage)
        guard let current = target.current() else { return false }
        let landed = storage.library.secretLandings.latest(current.owners)
        let dialed = target.source.map(Destination.init) ?? Destination(target.profiles.refreshingLinkedProfile(connection))
        return landed <= storage.library.landingsRead && current.destination == dialed
    }

    // Where a reader that holds a saved connection's secrets past one read, as the editor, read them: the library's
    // destination for the connection, the connection and profiles it named, and how many landings there had been.
    struct Reading {
        let connectionId: UUID
        fileprivate let destination: Destination?
        fileprivate let owners: [UUID]
        fileprivate let sequence: UInt64
    }

    // For a reader about to show a saved connection's secrets: a secret of the connection or its profiles that landed
    // since the library was read is for where the core's file points, so the library is read back first.
    static func readLandingsBack(for connectionId: UUID, storage: ConnectionStorage = .shared) {
        guard let stored = storage.loadConnection(id: connectionId) else { return }
        let library = storage.library
        if library.secretLandings.latest(parents(of: stored)) > library.landingsRead {
            storage.readCoreWrites()
        }
    }

    // Taken before the secrets are read. A landing the library has not read back fails `holds` until it does.
    static func reading(for connectionId: UUID, storage: ConnectionStorage = .shared) -> Reading {
        // Counted first: a landing between the count and the library read reads as one after the reading.
        let sequence = storage.library.secretLandings.sequence
        guard let current = storage.loadConnection(id: connectionId) else {
            return Reading(connectionId: connectionId, destination: nil, owners: [], sequence: sequence)
        }
        return Reading(
            connectionId: connectionId,
            destination: Destination(SSHProfileStorage(connectionStorage: storage).refreshingLinkedProfile(current)),
            owners: parents(of: current),
            sequence: sequence
        )
    }

    // True when a secret of the connection, or of a profile it named then or names now, landed after `reading`, or one
    // is still unread by the library.
    static func landed(since reading: Reading, storage: ConnectionStorage = .shared) -> Bool {
        guard let current = storage.loadConnection(id: reading.connectionId) else { return true }
        let library = storage.library
        let latest = library.secretLandings.latest(reading.owners + parents(of: current))
        return latest > reading.sequence || latest > library.landingsRead
    }

    // Whether a secret read at `reading` still goes where the connection points: the library points it where it did
    // then, and nothing of it or its profiles landed since.
    static func holds(_ reading: Reading, storage: ConnectionStorage = .shared) -> Bool {
        guard let destination = reading.destination,
              let current = storage.loadConnection(id: reading.connectionId),
              !landed(since: reading, storage: storage)
        else { return false }
        return Destination(SSHProfileStorage(connectionStorage: storage).refreshingLinkedProfile(current)) == destination
    }

    // The connection a read is for: the library's copy when it holds one, else the row itself, as Test Connection's
    // copy or a Team Library row, whose linked profiles' secrets still count.
    @MainActor
    private struct Target {
        let storage: ConnectionStorage
        let profiles: SSHProfileStorage
        let id: UUID
        let saved: Bool
        // The dial's source when it names this connection.
        let source: DatabaseConnection?
        // A row the library does not hold, before a tunnel rewrote it.
        let row: DatabaseConnection

        init(_ connection: DatabaseConnection, source: DatabaseConnection?, storage: ConnectionStorage) {
            self.storage = storage
            profiles = SSHProfileStorage(connectionStorage: storage)
            id = connection.id
            saved = storage.loadConnection(id: connection.id) != nil
            self.source = source.flatMap { $0.id == connection.id ? $0 : nil }
            row = self.source ?? connection
        }

        // Fixed before anything is read again: the dial's source as it took its profile, else the library's copy
        // through its profiles as they stand now, else the row as it names its SSH server.
        func dialed() -> Destination {
            if let source {
                return Destination(source)
            }
            if let stored = storage.loadConnection(id: id) {
                return Destination(profiles.refreshingLinkedProfile(stored))
            }
            return Destination(row)
        }

        // Nil once a saved connection is gone.
        func current() -> (destination: Destination, owners: [UUID])? {
            if let stored = storage.loadConnection(id: id) {
                return (Destination(profiles.refreshingLinkedProfile(stored)), DialedSecrets.parents(of: stored))
            }
            guard !saved else { return nil }
            return (Destination(profiles.refreshingLinkedProfile(row)), DialedSecrets.parents(of: row))
        }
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
    // writes into its copy, the settings only this Mac reads, and the published SSH route, which names what a device
    // resolved: this Mac dials through its own SSH config and records its own route after the tunnel opens.
    fileprivate struct Destination: Equatable {
        let route: ConnectionDestination
        let username: String
        let tls: [String]
        let sshAccounts: [String]
        let sshProfile: UUID?
        let credentialProfile: UUID?

        init(_ connection: DatabaseConnection) {
            var routed = connection
            // A commit mode or an environment label changes how a session behaves, never where it dials.
            routed.additionalFields[DatabaseConnection.commitModeKey] = nil
            routed.additionalFields[ConnectionEnvironment.fieldKey] = nil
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
