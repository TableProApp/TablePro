//
//  NativeDumpToolResolutionTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct NativeDumpToolResolutionTests {
    private static let searchedFolders = ["/usr/bin", "/bin", "/opt/homebrew/bin"]
    private static let backupFile = URL(fileURLWithPath: "/tmp/out.dump")

    // Answers only for the family the engine should ask with, as the core's keg scan does.
    private func lookup(
        family expected: ToolFamily,
        hits: [String: [NativeDumpToolCandidate]]
    ) -> NativeDumpToolLookup {
        NativeDumpToolLookup(
            locate: { names, family in
                guard family == expected else { return .notFound(searched: Self.searchedFolders) }
                for name in names {
                    if let first = hits[name]?.first {
                        return .found(path: first.path, source: first.source)
                    }
                }
                return .notFound(searched: Self.searchedFolders)
            },
            locateAll: { name, family in
                family == expected ? hits[name] ?? [] : []
            },
            environment: { .fallback }
        )
    }

    private func tool(_ type: DatabaseType) throws -> NativeDumpDescriptor.CommandLineTool {
        try #require(NativeDumpRegistry.descriptor(for: type)?.commandLineTool)
    }

    private func versionScript(at url: URL, printing version: String) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("#!/bin/sh\necho 'pg_dump (PostgreSQL) \(version)'\n".utf8).write(to: url)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
    }

    @Test("A MySQL backup finds a keg-only mysql-client that no PATH folder holds")
    func mysqlFindsKegOnlyClient() async throws {
        let keg = "/opt/homebrew/opt/mysql-client/bin/mysqldump"
        let mysql = try tool(.mysql)
        let resolution = await NativeDumpService.resolve(
            tool: mysql,
            kind: .backup,
            serverVersion: "8.4.3",
            fileURL: Self.backupFile,
            lookup: lookup(family: .mySQL, hits: ["mysqldump": [NativeDumpToolCandidate(path: keg, source: .fallback)]])
        )
        #expect(resolution == .found(name: "mysqldump", path: keg, versionText: nil))
    }

    @Test("A Redshift backup finds a keg-only libpq that no PATH folder holds")
    func redshiftFindsKegOnlyLibpq() async throws {
        let keg = "/opt/homebrew/opt/libpq/bin/pg_dump"
        let redshift = try tool(.redshift)
        let resolution = await NativeDumpService.resolve(
            tool: redshift,
            kind: .backup,
            serverVersion: "8.0.2",
            fileURL: Self.backupFile,
            lookup: lookup(family: .postgres, hits: ["pg_dump": [NativeDumpToolCandidate(path: keg, source: .fallback)]])
        )
        #expect(resolution == .found(name: "pg_dump", path: keg, versionText: nil))
    }

    @Test("PostgreSQL with no server version takes the lookup's first keg")
    func postgresUnknownVersionTakesFallback() async throws {
        let libpq = "/opt/homebrew/opt/libpq/bin/pg_dump"
        let postgres = try tool(.postgresql)
        let resolution = await NativeDumpService.resolve(
            tool: postgres,
            kind: .backup,
            serverVersion: nil,
            fileURL: Self.backupFile,
            lookup: lookup(family: .postgres, hits: ["pg_dump": [
                NativeDumpToolCandidate(path: libpq, source: .fallback),
                NativeDumpToolCandidate(path: "/opt/homebrew/opt/postgresql@17/bin/pg_dump", source: .fallback)
            ]])
        )
        #expect(resolution == .found(name: "pg_dump", path: libpq, versionText: nil))
    }

    @Test("PostgreSQL with a known server version keeps the PATH tool when it can dump, else the newest compatible")
    func postgresKnownVersionChoosesAsBefore() async throws {
        let base = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("dump-resolution-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: base) }
        let onPath = base.appendingPathComponent("bin/pg_dump")
        let libpq = base.appendingPathComponent("opt/libpq/bin/pg_dump")
        let fourteen = base.appendingPathComponent("opt/postgresql@14/bin/pg_dump")
        try versionScript(at: onPath, printing: "17.11")
        try versionScript(at: libpq, printing: "18.6")
        try versionScript(at: fourteen, printing: "14.13")
        let postgres = try tool(.postgresql)
        let installed = lookup(family: .postgres, hits: ["pg_dump": [
            NativeDumpToolCandidate(path: onPath.path, source: .shellPath),
            NativeDumpToolCandidate(path: libpq.path, source: .fallback),
            NativeDumpToolCandidate(path: fourteen.path, source: .fallback)
        ]])

        let current = await NativeDumpService.resolve(
            tool: postgres, kind: .backup, serverVersion: "12.22", fileURL: Self.backupFile, lookup: installed
        )
        #expect(current == .found(name: "pg_dump", path: onPath.path, versionText: "pg_dump (PostgreSQL) 17.11"))

        let old = await NativeDumpService.resolve(
            tool: postgres, kind: .backup, serverVersion: "9.1.24", fileURL: Self.backupFile, lookup: installed
        )
        #expect(old == .found(name: "pg_dump", path: fourteen.path, versionText: "pg_dump (PostgreSQL) 14.13"))
    }

    @Test("A PostgreSQL or Redshift restore takes a pg_restore that reads the archive", arguments: [
        DatabaseType.postgresql, .redshift
    ])
    func restoreFollowsTheArchive(type: DatabaseType) async throws {
        let base = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("dump-restore-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: base) }
        let onPath = base.appendingPathComponent("bin/pg_restore")
        let seventeen = base.appendingPathComponent("opt/postgresql@17/bin/pg_restore")
        try versionScript(at: onPath, printing: "14.25")
        try versionScript(at: seventeen, printing: "17.11")
        let archive = base.appendingPathComponent("shop.dump")
        try Data(Array("PGDMP".utf8) + [1, 16, 0]).write(to: archive)
        let installed = lookup(family: .postgres, hits: ["pg_restore": [
            NativeDumpToolCandidate(path: onPath.path, source: .shellPath),
            NativeDumpToolCandidate(path: seventeen.path, source: .fallback)
        ]])

        let restore = await NativeDumpService.resolve(
            tool: try tool(type), kind: .restore, serverVersion: "14.13", fileURL: archive, lookup: installed
        )
        #expect(restore == .found(name: "pg_restore", path: seventeen.path, versionText: "pg_dump (PostgreSQL) 17.11"))
    }

    // A second probe that timed out, or answered differently, would decide the flags without the pick's checks.
    @Test("PostgreSQL and Redshift keep the version the pick read and never ask the tool again", arguments: [
        DatabaseType.postgresql, .redshift
    ])
    func postgresKeepsThePickedVersion(type: DatabaseType) throws {
        let base = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("dump-identify-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: base) }
        let restore = base.appendingPathComponent("bin/pg_restore")
        try versionScript(at: restore, printing: "9.6.24")
        let picked = try tool(type).identify(name: "pg_restore", path: restore.path, versionText: "pg_restore (PostgreSQL) 17.11")
        #expect(picked.versionText == "pg_restore (PostgreSQL) 17.11")
        let unread = try tool(type).identify(name: "pg_restore", path: restore.path, versionText: nil)
        #expect(unread.versionText == nil)
    }

    @Test("A tool found nowhere names the folders that were searched", arguments: [DatabaseType.mysql, .postgresql])
    func missingToolNamesTheSearchedFolders(type: DatabaseType) async throws {
        let commandLineTool = try tool(type)
        let nothing = lookup(family: .other, hits: [:])

        let resolution = await NativeDumpService.resolve(
            tool: commandLineTool, kind: .backup, serverVersion: "16.4", fileURL: Self.backupFile, lookup: nothing
        )
        #expect(resolution == .missing(searched: Self.searchedFolders))

        let expected = NativeDumpError.binaryNotFound(
            name: commandLineTool.binaries(for: .backup).formatted(.list(type: .or)),
            installHint: commandLineTool.installHint,
            searched: Self.searchedFolders
        )
        await #expect(throws: expected) {
            try await NativeDumpService.resolveExecutable(
                tool: commandLineTool, kind: .backup, serverVersion: "16.4", fileURL: Self.backupFile, lookup: nothing
            )
        }
        #expect(expected.errorDescription?.contains("/opt/homebrew/bin") == true)
    }
}
