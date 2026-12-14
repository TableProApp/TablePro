//
//  PostgreSQLDumpToolCompatibility.swift
//  TablePro
//

import Foundation

enum PostgreSQLDumpToolCompatibility {
    struct Candidate: Equatable, Sendable {
        let path: String
        let version: PostgreSQLServerVersion
    }

    /// `pg_dump` learned `-d` in 9.3, and every argument list here names the database with it.
    /// Measured: 9.2.23 answers `invalid option -- 'd'`, 9.3.25 runs.
    static let oldestUsableTool = PostgreSQLServerVersion(number: 90_300)

    private static let toolsDroppingPreNinePointTwoServers = PostgreSQLServerVersion(number: 150_000)
    private static let toolsDroppingPreEightServers = PostgreSQLServerVersion(number: 100_000)

    static func oldestServer(for tool: PostgreSQLServerVersion) -> PostgreSQLServerVersion {
        if tool >= toolsDroppingPreNinePointTwoServers {
            return PostgreSQLServerVersion(number: 90_200)
        }
        if tool >= toolsDroppingPreEightServers {
            return PostgreSQLServerVersion(number: 80_000)
        }
        return PostgreSQLServerVersion(number: 70_000)
    }

    static func canDump(server: PostgreSQLServerVersion, with tool: PostgreSQLServerVersion) -> Bool {
        guard tool >= oldestUsableTool else { return false }
        guard server.majorReleaseNumber <= tool.majorReleaseNumber else { return false }
        return server >= oldestServer(for: tool)
    }

    // pg_restore learned `--no-publications` and `--no-subscriptions` in 10.
    static let replicationSwitchesRelease = PostgreSQLServerVersion(number: 100_000)

    // pg_restore refuses an archive newer than its own format; the minors are `K_VERS_MINOR` in pg_backup_archiver.h.
    static let newestKnownArchiveMinor = 16

    // A custom archive opens with its header. A tar one opens with its first member's name, toc.dat, whose
    // contents, the same header, start at byte 512.
    static func archiveFormatMinor(at url: URL) -> Int? {
        let file = url.resolvingSymlinksInPath()
        // A pipe or device would block the open, or lose the bytes pg_restore reads.
        guard (try? file.resourceValues(forKeys: [.isRegularFileKey]))?.isRegularFile == true,
              let handle = try? FileHandle(forReadingFrom: file) else { return nil }
        defer { try? handle.close() }
        guard let data = try? handle.read(upToCount: 520) else { return nil }
        let bytes = [UInt8](data)
        let start = bytes.starts(with: Array("toc.dat\0".utf8)) ? 512 : 0
        guard bytes.count >= start + 8 else { return nil }
        let header = Array(bytes[start..<start + 8])
        guard header.prefix(5).elementsEqual("PGDMP".utf8), header[5] == 1 else { return nil }
        return Int(header[6])
    }

    // 1.13 arrived in patch releases of every branch then supported, so each branch has its own first reader.
    static func reads(archiveMinor minor: Int, with tool: PostgreSQLServerVersion) -> Bool {
        let firstReaders: [Int] = switch minor {
        case ...12: []
        case 13: [90_322, 90_417, 90_512, 90_608, 100_003, 110_000]
        case 14: [120_000]
        case 15: [160_000]
        case 16: [170_000]
        default: [Int.max]
        }
        let readers = firstReaders.map(PostgreSQLServerVersion.init(number:))
        guard let newestBranch = readers.last, tool < newestBranch else { return true }
        return readers.contains { $0.majorReleaseNumber == tool.majorReleaseNumber && tool >= $0 }
    }

    // The oldest major release from `floor` that reads the archive, for a refusal to name; 17 reads every format above.
    static func oldestReader(ofArchiveMinor minor: Int?, from floor: PostgreSQLServerVersion) -> PostgreSQLServerVersion {
        let releases = ([90_300, 90_400, 90_500, 90_600] + (10...17).map { $0 * 10_000 })
            .map(PostgreSQLServerVersion.init(number:))
        return releases.first { release in
            release >= floor && (minor.map { reads(archiveMinor: $0, with: release) } ?? true)
        } ?? floor
    }

    static func restoreRefusal(found: [Candidate], required: PostgreSQLServerVersion, toolName: String) -> String {
        let requirement = String(
            format: String(localized: "This restore needs %1$@ %2$@ or later."), toolName, required.majorReleaseName
        )
        return [requirement, installHint(newestUsableTool: nil), foundSentence(found, toolName: toolName)]
            .compactMap { $0 }
            .joined(separator: " ")
    }

    private static func foundSentence(_ found: [Candidate], toolName: String) -> String? {
        let versions = Array(Set(found.map { $0.version })).sorted()
        guard !versions.isEmpty else { return nil }
        return String(
            format: String(localized: "Found %1$@ %2$@."), toolName, versions.map(\.fullName).formatted(.list(type: .and))
        )
    }

    /// The newest tool release that still reaches this server, or nil when every later release does.
    /// `pg_dump` 10 dropped servers before 8.0 and 15 dropped servers before 9.2, so a 7.x server
    /// needs 9.6 or earlier and an 8.x or 9.1 server needs 14 or earlier.
    static func newestUsableTool(for server: PostgreSQLServerVersion) -> PostgreSQLServerVersion? {
        let ceilings = [
            (dropsServersBelow: 80_000, newestTool: 90_600),
            (dropsServersBelow: 90_200, newestTool: 140_000)
        ]
        for ceiling in ceilings where server.number < ceiling.dropsServersBelow {
            return PostgreSQLServerVersion(number: ceiling.newestTool)
        }
        return nil
    }

    static func choose(
        for server: PostgreSQLServerVersion,
        preferred: Candidate?,
        others: [Candidate]
    ) -> Candidate? {
        if let preferred, canDump(server: server, with: preferred.version) {
            return preferred
        }
        return others
            .filter { canDump(server: server, with: $0.version) }
            .max { $0.version < $1.version }
    }

    private static func installHint(newestUsableTool: PostgreSQLServerVersion?) -> String {
        guard let newestUsableTool else { return String(localized: "Install it with “brew install libpq”.") }
        guard newestUsableTool >= PostgreSQLServerVersion(number: 100_000) else {
            return String(
                format: String(localized: "Install one from PostgreSQL %@ or earlier."),
                newestUsableTool.majorReleaseName
            )
        }
        return String(
            format: String(localized: "Install one with “brew install postgresql@%@”."),
            newestUsableTool.majorReleaseName
        )
    }

    static func refusal(
        for server: PostgreSQLServerVersion,
        found: [Candidate],
        toolName: String
    ) -> String {
        let oldest = PostgreSQLServerVersion.release(
            max(oldestUsableTool.majorReleaseNumber, server.majorReleaseNumber)
        )
        let oldestName = oldest.majorReleaseName
        let requirement: String
        if let newest = newestUsableTool(for: server) {
            requirement = String(
                format: String(localized: "PostgreSQL %1$@ needs %2$@ %3$@ to %4$@."),
                server.majorReleaseName, toolName, oldestName, newest.majorReleaseName
            )
        } else {
            requirement = String(
                format: String(localized: "PostgreSQL %1$@ needs %2$@ %3$@ or later."),
                server.majorReleaseName, toolName, oldestName
            )
        }
        let install = installHint(newestUsableTool: newestUsableTool(for: server))
        return [requirement, install, foundSentence(found, toolName: toolName)]
            .compactMap { $0 }
            .joined(separator: " ")
    }
}
