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

    private func probe(_ versions: [String: Int]) -> (String) -> PostgreSQLDumpToolLocator.ProbedVersion {
        { path in
            guard let number = versions[path] else { return .unknown }
            return .known(PostgreSQLServerVersion(number: number))
        }
    }

    @Test("With no server version the PATH binary is taken as it always was")
    func unknownServerTakesPathBinary() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_dump",
            serverVersion: nil,
            installed: [onPath("/usr/bin/pg_dump"), fallback("/opt/homebrew/opt/libpq/bin/pg_dump")],
            probe: { _ in .known(PostgreSQLServerVersion(number: 170_011)) }
        )
        #expect(selection == .found(path: "/usr/bin/pg_dump"))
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
        #expect(selection == .found(path: "/opt/homebrew/opt/libpq/bin/pg_dump"))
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
            probe: { _ in .known(PostgreSQLServerVersion(number: 170_011)) }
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
        #expect(selection == .found(path: "/usr/local/bin/pg_dump"))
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
        #expect(selection == .found(path: "/opt/homebrew/opt/postgresql@14/bin/pg_dump"))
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
        #expect(selection == .found(path: "/opt/homebrew/opt/postgresql@17/bin/pg_dump"))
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
        #expect(selection == .found(path: "/usr/local/bin/pg_dump"))
    }

    @Test("pg_restore is matched to the server by the same rule as pg_dump")
    func restoreBinaryFollowsTheSameRule() {
        let selection = PostgreSQLDumpToolLocator.select(
            binary: "pg_restore",
            serverVersion: "9.1.24",
            installed: [onPath("/opt/homebrew/bin/pg_restore")],
            probe: { _ in .known(PostgreSQLServerVersion(number: 170_011)) }
        )
        guard case .incompatible(let message) = selection else {
            Issue.record("expected an incompatible selection, got \(selection)")
            return
        }
        #expect(message.contains("pg_restore"))
        #expect(!message.contains("pg_dump"))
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
