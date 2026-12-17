//
//  PostgreSQLDumpToolLocator.swift
//  TablePro
//

import Foundation
import os

enum PostgreSQLDumpToolLocator {
    private static let logger = Logger(subsystem: "com.TablePro", category: "PostgreSQLDumpToolLocator")

    static let versionProbeTimeout: TimeInterval = 3

    // An unreadable version is still used when nothing better is found: refusing it would hide a tool that worked before.
    enum ProbedVersion: Equatable, Sendable {
        case known(PostgreSQLServerVersion, output: String)
        case unknown
    }

    // Only the shell's own pick may be preferred, so a keg the shell cannot see never beats it.
    static func select(
        binary: String,
        serverVersion: String?,
        installed: [NativeDumpToolCandidate],
        probe: (String) -> ProbedVersion = { probeVersion(of: $0) }
    ) -> NativeDumpToolSelection {
        guard let server = PostgreSQLServerVersion(serverVersion) else {
            return installed.first.map { .found(path: $0.path, versionText: nil) } ?? .missing
        }

        var outputs: [String: String] = [:]
        let preferredPath = installed.first { $0.source == .shellPath }?.path
        var preferred: PostgreSQLDumpToolCompatibility.Candidate?
        var unknownVersionPaths: [String] = []
        if let preferredPath {
            switch probe(preferredPath) {
            case .known(let version, let output):
                preferred = .init(path: preferredPath, version: version)
                outputs[preferredPath] = output
            case .unknown:
                unknownVersionPaths.append(preferredPath)
            }
        }
        if let preferred, PostgreSQLDumpToolCompatibility.canDump(server: server, with: preferred.version) {
            return chosen(
                path: preferred.path, version: preferred.version, output: outputs[preferred.path], server: server, binary: binary
            )
        }

        var others: [PostgreSQLDumpToolCompatibility.Candidate] = []
        for candidate in installed where candidate.path != preferredPath {
            switch probe(candidate.path) {
            case .known(let version, let output):
                others.append(.init(path: candidate.path, version: version))
                outputs[candidate.path] = output
            case .unknown:
                unknownVersionPaths.append(candidate.path)
            }
        }

        if let choice = PostgreSQLDumpToolCompatibility.choose(for: server, preferred: nil, others: others) {
            return chosen(path: choice.path, version: choice.version, output: outputs[choice.path], server: server, binary: binary)
        }
        if let fallback = unknownVersionPaths.first {
            logger.warning(
                """
                \(binary, privacy: .public) at \(fallback, privacy: .private(mask: .hash)) reports no readable version; \
                using it for a \(server.majorReleaseName, privacy: .public) server
                """
            )
            return .found(path: fallback, versionText: nil)
        }

        let found = ([preferred].compactMap { $0 }) + others
        guard !found.isEmpty else { return .missing }
        return .incompatible(
            PostgreSQLDumpToolCompatibility.refusal(for: server, found: found, toolName: binary)
        )
    }

    // pg_restore checks no server version, but leaves out only the replication entries its own release knows, so a
    // server from 10 needs its own major release or a newer one, and an unknown server one from 10, the first with
    // the switch. A newer one sets session settings the server may not know (17 adds `transaction_timeout`), so the
    // closest release at or above the server's wins, newest minor first, then the newest that reads the archive.
    static func selectForRestore(
        binary: String,
        serverVersion: String?,
        archiveMinor: Int?,
        installed: [NativeDumpToolCandidate],
        probe: (String) -> ProbedVersion = { probeVersion(of: $0) }
    ) -> NativeDumpToolSelection {
        let server = PostgreSQLServerVersion(serverVersion)
        let replication = PostgreSQLDumpToolCompatibility.replicationSwitchesRelease
        let floor: PostgreSQLServerVersion = switch server {
        case .some(let server) where server < replication: PostgreSQLDumpToolCompatibility.oldestUsableTool
        case .some(let server): PostgreSQLServerVersion(number: server.majorReleaseNumber * 100)
        case nil: replication
        }
        let archive = archiveMinor.flatMap { $0 <= PostgreSQLDumpToolCompatibility.newestKnownArchiveMinor ? $0 : nil }

        var found: [PostgreSQLDumpToolCompatibility.Candidate] = []
        var outputs: [String: String] = [:]
        var unknownVersionPaths: [String] = []
        for candidate in installed {
            switch probe(candidate.path) {
            case .known(let version, let output):
                found.append(.init(path: candidate.path, version: version))
                outputs[candidate.path] = output
            case .unknown:
                unknownVersionPaths.append(candidate.path)
            }
        }
        let usable = found.filter { candidate in
            candidate.version >= floor
                && (archive.map { PostgreSQLDumpToolCompatibility.reads(archiveMinor: $0, with: candidate.version) } ?? true)
        }
        let atOrAbove = usable.filter { candidate in
            server.map { candidate.version.majorReleaseNumber >= $0.majorReleaseNumber } ?? false
        }
        let closest = atOrAbove.map(\.version.majorReleaseNumber).min()
        let pool = closest.map { major in atOrAbove.filter { $0.version.majorReleaseNumber == major } } ?? usable
        if let pick = pool.max(by: { $0.version < $1.version }) {
            return chosen(path: pick.path, version: pick.version, output: outputs[pick.path], server: server, binary: binary)
        }
        if let fallback = unknownVersionPaths.first {
            logger.warning(
                "\(binary, privacy: .public) at \(fallback, privacy: .private(mask: .hash)) reports no readable version; using it"
            )
            return .found(path: fallback, versionText: nil)
        }
        guard !found.isEmpty else { return .missing }
        return .incompatible(PostgreSQLDumpToolCompatibility.restoreRefusal(
            found: found,
            required: PostgreSQLDumpToolCompatibility.oldestReader(ofArchiveMinor: archive, from: floor),
            toolName: binary
        ))
    }

    static func probeVersion(of path: String, timeout: TimeInterval = versionProbeTimeout) -> ProbedVersion {
        guard let output = CLIToolVersionProbe.versionOutput(of: path, timeout: timeout)?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              let version = PostgreSQLServerVersion(output) else {
            return .unknown
        }
        return .known(version, output: output)
    }

    private static func chosen(
        path: String,
        version: PostgreSQLServerVersion,
        output: String?,
        server: PostgreSQLServerVersion?,
        binary: String
    ) -> NativeDumpToolSelection {
        logger.info(
            """
            \(binary, privacy: .public) \(version.fullName, privacy: .public) at \(path, privacy: .private(mask: .hash)) \
            for a PostgreSQL \(server?.fullName ?? "unknown", privacy: .public) server
            """
        )
        return .found(path: path, versionText: output)
    }
}
