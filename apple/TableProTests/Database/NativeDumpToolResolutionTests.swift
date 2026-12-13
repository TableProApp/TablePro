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
            lookup: lookup(family: .mySQL, hits: ["mysqldump": [NativeDumpToolCandidate(path: keg, source: .fallback)]])
        )
        #expect(resolution == .found(name: "mysqldump", path: keg))
    }

    @Test("A Redshift backup finds a keg-only libpq that no PATH folder holds")
    func redshiftFindsKegOnlyLibpq() async throws {
        let keg = "/opt/homebrew/opt/libpq/bin/pg_dump"
        let redshift = try tool(.redshift)
        let resolution = await NativeDumpService.resolve(
            tool: redshift,
            kind: .backup,
            serverVersion: "8.0.2",
            lookup: lookup(family: .postgres, hits: ["pg_dump": [NativeDumpToolCandidate(path: keg, source: .fallback)]])
        )
        #expect(resolution == .found(name: "pg_dump", path: keg))
    }

    @Test("PostgreSQL with no server version takes the lookup's first keg")
    func postgresUnknownVersionTakesFallback() async throws {
        let libpq = "/opt/homebrew/opt/libpq/bin/pg_dump"
        let postgres = try tool(.postgresql)
        let resolution = await NativeDumpService.resolve(
            tool: postgres,
            kind: .backup,
            serverVersion: nil,
            lookup: lookup(family: .postgres, hits: ["pg_dump": [
                NativeDumpToolCandidate(path: libpq, source: .fallback),
                NativeDumpToolCandidate(path: "/opt/homebrew/opt/postgresql@17/bin/pg_dump", source: .fallback)
            ]])
        )
        #expect(resolution == .found(name: "pg_dump", path: libpq))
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
            tool: postgres, kind: .backup, serverVersion: "12.22", lookup: installed
        )
        #expect(current == .found(name: "pg_dump", path: onPath.path))

        let old = await NativeDumpService.resolve(
            tool: postgres, kind: .backup, serverVersion: "9.1.24", lookup: installed
        )
        #expect(old == .found(name: "pg_dump", path: fourteen.path))
    }

    @Test("A tool found nowhere names the folders that were searched", arguments: [DatabaseType.mysql, .postgresql])
    func missingToolNamesTheSearchedFolders(type: DatabaseType) async throws {
        let commandLineTool = try tool(type)
        let nothing = lookup(family: .other, hits: [:])

        let resolution = await NativeDumpService.resolve(
            tool: commandLineTool, kind: .backup, serverVersion: "16.4", lookup: nothing
        )
        #expect(resolution == .missing(searched: Self.searchedFolders))

        let expected = NativeDumpError.binaryNotFound(
            name: commandLineTool.binaries(for: .backup).formatted(.list(type: .or)),
            installHint: commandLineTool.installHint,
            searched: Self.searchedFolders
        )
        await #expect(throws: expected) {
            try await NativeDumpService.resolveExecutable(
                tool: commandLineTool, kind: .backup, serverVersion: "16.4", lookup: nothing
            )
        }
        #expect(expected.errorDescription?.contains("/opt/homebrew/bin") == true)
    }
}
