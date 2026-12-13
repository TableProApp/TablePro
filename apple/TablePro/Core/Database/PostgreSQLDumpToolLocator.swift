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
        case known(PostgreSQLServerVersion)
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
            return installed.first.map { .found(path: $0.path) } ?? .missing
        }

        let preferredPath = installed.first { $0.source == .shellPath }?.path
        var preferred: PostgreSQLDumpToolCompatibility.Candidate?
        var unknownVersionPaths: [String] = []
        if let preferredPath {
            switch probe(preferredPath) {
            case .known(let version):
                preferred = .init(path: preferredPath, version: version)
            case .unknown:
                unknownVersionPaths.append(preferredPath)
            }
        }
        if let preferred, PostgreSQLDumpToolCompatibility.canDump(server: server, with: preferred.version) {
            return chosen(path: preferred.path, version: preferred.version, server: server, binary: binary)
        }

        var others: [PostgreSQLDumpToolCompatibility.Candidate] = []
        for candidate in installed where candidate.path != preferredPath {
            switch probe(candidate.path) {
            case .known(let version):
                others.append(.init(path: candidate.path, version: version))
            case .unknown:
                unknownVersionPaths.append(candidate.path)
            }
        }

        if let choice = PostgreSQLDumpToolCompatibility.choose(for: server, preferred: nil, others: others) {
            return chosen(path: choice.path, version: choice.version, server: server, binary: binary)
        }
        if let fallback = unknownVersionPaths.first {
            logger.warning(
                """
                \(binary, privacy: .public) at \(fallback, privacy: .private(mask: .hash)) reports no readable version; \
                using it for a \(server.majorReleaseName, privacy: .public) server
                """
            )
            return .found(path: fallback)
        }

        let found = ([preferred].compactMap { $0 }) + others
        guard !found.isEmpty else { return .missing }
        return .incompatible(
            PostgreSQLDumpToolCompatibility.refusal(for: server, found: found, toolName: binary)
        )
    }

    static func probeVersion(of path: String, timeout: TimeInterval = versionProbeTimeout) -> ProbedVersion {
        guard let output = CLIToolVersionProbe.versionOutput(of: path, timeout: timeout),
              let version = PostgreSQLServerVersion(output) else {
            return .unknown
        }
        return .known(version)
    }

    private static func chosen(
        path: String,
        version: PostgreSQLServerVersion,
        server: PostgreSQLServerVersion,
        binary: String
    ) -> NativeDumpToolSelection {
        logger.info(
            """
            \(binary, privacy: .public) \(version.fullName, privacy: .public) at \(path, privacy: .private(mask: .hash)) \
            for a PostgreSQL \(server.fullName, privacy: .public) server
            """
        )
        return .found(path: path)
    }
}
