//
//  PostgreSQLDumpToolLocatorTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct PostgreSQLDumpToolLocatorTests {
    private func onPath(_ path: String) -> NativeDumpToolCandidate {
        NativeDumpToolCandidate(path: path, source: .shellPath)
    }

    private func fallback(_ path: String) -> NativeDumpToolCandidate {
        NativeDumpToolCandidate(path: path, source: .fallback)
    }

    private func output(_ number: Int) -> String {
        "pg_dump (PostgreSQL) \(PostgreSQLServerVersion(number: number).fullName)"
    }

    private func probe(_ versions: [String: Int]) -> (String) -> PostgreSQLDumpToolLocator.ProbedVersion {
        { path in
            guard let number = versions[path] else { return .unknown }
            return .known(PostgreSQLServerVersion(number: number), output: output(number))
        }
    }

    @Test("With no server version the PATH binary is taken as it always was")
    func unknownServerTakesPathBinary() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_dump",
            serverVersion: nil,
            installed: [onPath("/usr/bin/pg_dump"), fallback("/opt/homebrew/opt/libpq/bin/pg_dump")],
            probe: { _ in .known(PostgreSQLServerVersion(number: 170_011), output: self.output(170_011)) }
        )
        #expect(selection == .found(path: "/usr/bin/pg_dump", versionText: nil))
    }

    @Test("With no server version and nothing on PATH the first keg is taken")
    func unknownServerTakesFirstFallback() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_dump",
            serverVersion: nil,
            installed: [
                fallback("/opt/homebrew/opt/libpq/bin/pg_dump"),
                fallback("/opt/homebrew/opt/postgresql@14/bin/pg_dump")
            ],
            probe: { _ in .unknown }
        )
        #expect(selection == .found(path: "/opt/homebrew/opt/libpq/bin/pg_dump", versionText: nil))
    }

    @Test("Nothing installed is missing, not incompatible")
    func nothingInstalledIsMissing() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_dump",
            serverVersion: "9.1.24",
            installed: [],
            probe: { _ in .unknown }
        )
        #expect(selection == .missing)
    }

    @Test("An installed tool that cannot reach the server is incompatible, and the message names both")
    func incompatibleNamesTheVersions() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_dump",
            serverVersion: "9.1.24",
            installed: [onPath("/opt/homebrew/bin/pg_dump")],
            probe: { _ in .known(PostgreSQLServerVersion(number: 170_011), output: self.output(170_011)) }
        )
        guard case .incompatible(let message) = selection else {
            Issue.record("expected an incompatible selection, got \(selection)")
            return
        }
        #expect(message.contains("PostgreSQL 9.1"))
        #expect(message.contains("pg_dump 9.3 to 14"))
        #expect(message.contains("17.11"))
    }

    @Test("A binary whose version cannot be read is used rather than hidden")
    func unreadableVersionIsStillUsed() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_dump",
            serverVersion: "9.1.24",
            installed: [onPath("/usr/local/bin/pg_dump")],
            probe: { _ in .unknown }
        )
        #expect(selection == .found(path: "/usr/local/bin/pg_dump", versionText: nil))
    }

    @Test("A compatible install beats both the PATH binary and an unreadable one")
    func compatibleInstallWins() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_dump",
            serverVersion: "9.1.24",
            installed: [
                onPath("/opt/homebrew/bin/pg_dump"),
                fallback("/opt/homebrew/opt/postgresql@14/bin/pg_dump"),
                fallback("/opt/homebrew/opt/postgresql@12/bin/pg_dump"),
                fallback("/Library/PostgreSQL/13/bin/pg_dump")
            ],
            probe: probe([
                "/opt/homebrew/bin/pg_dump": 170_011,
                "/opt/homebrew/opt/postgresql@14/bin/pg_dump": 140_013,
                "/opt/homebrew/opt/postgresql@12/bin/pg_dump": 120_022
            ])
        )
        #expect(selection == .found(path: "/opt/homebrew/opt/postgresql@14/bin/pg_dump", versionText: output(140_013)))
    }

    @Test("With nothing on PATH the newest compatible keg wins, whatever the lookup's order")
    func newestCompatibleKegWithoutPathHit() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_dump",
            serverVersion: "12.22",
            installed: [
                fallback("/opt/homebrew/opt/libpq/bin/pg_dump"),
                fallback("/opt/homebrew/opt/postgresql@17/bin/pg_dump")
            ],
            probe: probe([
                "/opt/homebrew/opt/libpq/bin/pg_dump": 160_004,
                "/opt/homebrew/opt/postgresql@17/bin/pg_dump": 170_011
            ])
        )
        #expect(selection == .found(path: "/opt/homebrew/opt/postgresql@17/bin/pg_dump", versionText: output(170_011)))
    }

    @Test("A keg listed first is never the preferred tool; the shell's pick still wins when it can dump")
    func onlyAShellPathHitIsPreferred() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_dump",
            serverVersion: "12.22",
            installed: [
                fallback("/opt/homebrew/opt/libpq/bin/pg_dump"),
                onPath("/usr/local/bin/pg_dump")
            ],
            probe: probe([
                "/opt/homebrew/opt/libpq/bin/pg_dump": 180_006,
                "/usr/local/bin/pg_dump": 170_011
            ])
        )
        #expect(selection == .found(path: "/usr/local/bin/pg_dump", versionText: output(170_011)))
    }

    private func restore(
        server: String?,
        archiveMinor: Int? = nil,
        installed: [NativeDumpToolCandidate],
        versions: [String: Int]
    ) -> NativeDumpToolSelection {
        PostgreSQLDumpToolLocator.selectForRestore(
            binary: "pg_restore", serverVersion: server, archiveMinor: archiveMinor, installed: installed, probe: probe(versions)
        )
    }

    // pg_backup_archiver.c: pg_restore 17 always sets `transaction_timeout`, which a 16 server refuses, in its own
    // language; and before 17.7 a publication's comment came back under `--no-publications`.
    @Test("A restore takes the server's own major release, newest minor first, over a newer one")
    func restoreTakesTheServersRelease() {
        let shell = onPath("/usr/local/bin/pg_restore")
        let sixteen = fallback("/opt/homebrew/opt/postgresql@16/bin/pg_restore")
        let seventeen = fallback("/opt/homebrew/opt/postgresql@17/bin/pg_restore")
        let selection = restore(
            server: "16.2",
            archiveMinor: 15,
            installed: [shell, seventeen, sixteen],
            versions: [shell.path: 160_004, seventeen.path: 170_011, sixteen.path: 160_011]
        )
        #expect(selection == .found(path: sixteen.path, versionText: output(160_011)))
    }

    @Test("Without the server's own release a restore takes the closest newer one, newest minor first")
    func restoreTakesTheClosestNewerRelease() {
        let shell = onPath("/usr/local/bin/pg_restore")
        let sixteen = fallback("/opt/homebrew/opt/postgresql@16/bin/pg_restore")
        let seventeen = fallback("/opt/homebrew/opt/postgresql@17/bin/pg_restore")
        let selection = restore(
            server: "15.8",
            archiveMinor: 14,
            installed: [shell, seventeen, sixteen],
            versions: [shell.path: 160_004, seventeen.path: 170_011, sixteen.path: 160_011]
        )
        #expect(selection == .found(path: sixteen.path, versionText: output(160_011)))
    }

    // Measured: pg_restore 14.25 on pg_dump 17's archive stops at `unsupported version (1.16) in file header`.
    @Test("A restore passes over the server's own release when it cannot read the archive")
    func restoreSkipsAReleaseTooOldForTheArchive() {
        let selection = restore(
            server: "14.13",
            archiveMinor: 16,
            installed: [onPath("/opt/homebrew/bin/pg_restore"), fallback("/opt/homebrew/opt/postgresql@17/bin/pg_restore")],
            versions: ["/opt/homebrew/bin/pg_restore": 140_025, "/opt/homebrew/opt/postgresql@17/bin/pg_restore": 170_011]
        )
        #expect(selection == .found(path: "/opt/homebrew/opt/postgresql@17/bin/pg_restore", versionText: output(170_011)))
    }

    @Test("Into a server before 10 a restore also takes the closest newer release")
    func restoreIntoAnOldServerTakesTheClosest() {
        let selection = restore(
            server: "9.1.24",
            archiveMinor: 14,
            installed: [onPath("/opt/homebrew/bin/pg_restore"), fallback("/opt/homebrew/opt/postgresql@14/bin/pg_restore")],
            versions: ["/opt/homebrew/bin/pg_restore": 170_011, "/opt/homebrew/opt/postgresql@14/bin/pg_restore": 140_025]
        )
        #expect(selection == .found(path: "/opt/homebrew/opt/postgresql@14/bin/pg_restore", versionText: output(140_025)))
    }

    // pg_backup_archiver.c: 14 filters no `PUBLICATION TABLES IN SCHEMA` entry, which 15 added.
    @Test("A pg_restore older than a server from 10 is refused, and before 10 only a server known to predate it takes one",
          arguments: [("15.8", 140_025, "15"), ("11.22", 90_624, "11"), (nil, 90_624, "10")] as [(String?, Int, String)])
    func restoreOlderThanTheServerIsRefused(server: String?, tool: Int, required: String) {
        let installed = [onPath("/usr/local/bin/pg_restore")]
        let refused = restore(server: server, installed: installed, versions: [installed[0].path: tool])
        guard case .incompatible(let message) = refused else {
            Issue.record("expected an incompatible selection, got \(refused)")
            return
        }
        #expect(message.contains("This restore needs pg_restore \(required) or later."))
        #expect(message.contains("brew install libpq"))
        #expect(message.contains(PostgreSQLServerVersion(number: tool).fullName))
    }

    @Test("A server before 10 takes a pg_restore before 10")
    func restoreBefore10IntoAnOldServer() {
        let installed = [onPath("/usr/local/bin/pg_restore")]
        #expect(restore(server: "9.6.24", archiveMinor: 13, installed: installed, versions: [installed[0].path: 90_624])
            == .found(path: installed[0].path, versionText: output(90_624)))
    }

    @Test("When no installed pg_restore reads the archive, the refusal names the first release that does")
    func restoreRefusalNamesTheArchiveRelease() {
        let refused = restore(
            server: "14.13",
            archiveMinor: 16,
            installed: [onPath("/opt/homebrew/bin/pg_restore")],
            versions: ["/opt/homebrew/bin/pg_restore": 140_025]
        )
        guard case .incompatible(let message) = refused else {
            Issue.record("expected an incompatible selection, got \(refused)")
            return
        }
        #expect(message.contains("This restore needs pg_restore 17 or later."))
        #expect(message.contains("14.25"))
        // 10.0 to 10.2 cannot read format 1.13, so the first whole release that can is 11.
        #expect(PostgreSQLDumpToolCompatibility.oldestReader(ofArchiveMinor: 13, from: .init(number: 100_000))
            == PostgreSQLServerVersion(number: 110_000))
    }

    @Test("A restore takes a pg_restore whose version cannot be read only when no known one qualifies")
    func restoreFallsBackToAnUnreadableVersion() {
        let unreadable = onPath("/usr/bin/pg_restore")
        let libpq = fallback("/opt/homebrew/opt/libpq/bin/pg_restore")
        #expect(restore(server: nil, installed: [unreadable, libpq], versions: [libpq.path: 180_006])
            == .found(path: libpq.path, versionText: output(180_006)))
        #expect(restore(server: "17.11", installed: [unreadable, libpq], versions: [libpq.path: 90_624])
            == .found(path: unreadable.path, versionText: nil))
        #expect(restore(server: "17.11", installed: [], versions: [:]) == .missing)
    }

    @Test("An archive format newer than any known one constrains nothing")
    func unknownArchiveFormatConstrainsNothing() {
        let selection = restore(
            server: "17.4",
            archiveMinor: 17,
            installed: [onPath("/opt/homebrew/bin/pg_restore")],
            versions: ["/opt/homebrew/bin/pg_restore": 170_011]
        )
        #expect(selection == .found(path: "/opt/homebrew/bin/pg_restore", versionText: output(170_011)))
    }

    // pg_backup_archiver.h at each tag: 1.13 arrived in 9.3.22, 9.4.17, 9.5.12, 9.6.8 and 10.3.
    @Test("A pg_restore reads an archive format from the first release of its branch that has it", arguments: [
        (12, 90_300, true), (13, 90_321, false), (13, 90_322, true), (13, 90_607, false), (13, 90_608, true),
        (13, 100_002, false), (13, 100_003, true), (13, 110_000, true), (14, 110_022, false), (14, 120_000, true),
        (15, 150_013, false), (15, 160_000, true), (16, 160_009, false), (16, 170_000, true), (16, 180_006, true),
        (17, 180_006, false),
    ] as [(Int, Int, Bool)])
    func archiveReaders(minor: Int, tool: Int, reads: Bool) {
        #expect(PostgreSQLDumpToolCompatibility.reads(archiveMinor: minor, with: PostgreSQLServerVersion(number: tool)) == reads)
    }

    // Measured with pg_dump 18.6: `-Fc` opens with `PGDMP` 1.16, `-Ft` with the member name toc.dat and `PGDMP` at 512.
    @Test("The archive's format is read from a custom or tar archive's header and nothing else")
    func archiveFormatComesFromTheHeader() throws {
        let base = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("pg-archive-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: base) }
        func file(_ bytes: [UInt8]) throws -> URL {
            let url = base.appendingPathComponent(UUID().uuidString)
            try Data(bytes).write(to: url)
            return url
        }
        func minor(_ url: URL) -> Int? { PostgreSQLDumpToolCompatibility.archiveFormatMinor(at: url) }
        let magic = Array("PGDMP".utf8)
        let tarName = Array("toc.dat".utf8) + [UInt8](repeating: 0, count: 505)
        #expect(minor(try file(magic + [1, 16, 0, 4, 8])) == 16)
        #expect(minor(try file(magic + [1, 14, 0])) == 14)
        #expect(minor(try file(tarName + magic + [1, 16, 0])) == 16)
        #expect(minor(try file(tarName + magic)) == nil)
        #expect(minor(try file(magic + [2, 0, 0])) == nil)
        #expect(minor(try file(magic + [1])) == nil)
        #expect(minor(try file(Array("-- PostgreSQL".utf8))) == nil)
        #expect(minor(base) == nil)
        #expect(minor(base.appendingPathComponent("missing")) == nil)

        let link = base.appendingPathComponent("link.dump")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: try file(magic + [1, 15, 0]))
        #expect(minor(link) == 15)

        // Opening a pipe with no writer would block for good.
        let pipe = base.appendingPathComponent("pipe.dump")
        #expect(mkfifo(pipe.path, 0o600) == 0)
        #expect(minor(pipe) == nil)
    }

    @Test("A probe that never answers is abandoned rather than left to hang")
    func versionProbeTimesOut() throws {
        let base = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("pg-locator-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: base) }
        let script = base.appendingPathComponent("hang.sh")
        try Data("#!/bin/sh\nsleep 30\n".utf8).write(to: script)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)

        let started = Date()
        let probed = PostgreSQLDumpToolLocator.probeVersion(of: script.path, timeout: 0.5)
        #expect(probed == .unknown)
        #expect(Date().timeIntervalSince(started) < 5)
    }
}
