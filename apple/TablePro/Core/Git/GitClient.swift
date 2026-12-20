//
//  GitClient.swift
//  TablePro
//

import Foundation
import os

internal struct GitCommandFailure: LocalizedError, Equatable {
    let exitCode: Int32
    let message: String

    var errorDescription: String? {
        message.isEmpty ? String(format: String(localized: "Git exited with status %d."), exitCode) : message
    }
}

internal struct GitUpstreamDivergence: Equatable, Sendable {
    let ahead: Int
    let behind: Int

    var hasDiverged: Bool { ahead > 0 && behind > 0 }
}

internal struct GitPullDiverged: Error, Equatable {
    let output: String
}

internal struct GitClient: Sendable {
    private static let logger = Logger(subsystem: "com.TablePro", category: "GitClient")

    let runner: GitProcessRunner

    static func make(
        locator: GitExecutableLocator = .system,
        tools: any ToolEnvironmentProviding = ShellEnvironmentService.shared
    ) -> GitClient? {
        locator.locate().map { GitClient(runner: GitProcessRunner(executableURL: $0, tools: tools)) }
    }

    func repositoryInfo(in directory: URL) async throws -> GitRepositoryInfo? {
        let result = try await runner.run(.repositoryInfo(in: directory))
        guard result.succeeded else {
            Self.logger.debug("Not a work tree: \(result.errorMessage, privacy: .private)")
            return nil
        }
        return GitRepositoryInfoParser.parse(result.standardOutput)
    }

    func hasCommits(in directory: URL) async throws -> Bool {
        try await headCommit(in: directory) != nil
    }

    func headCommit(in directory: URL) async throws -> String? {
        let result = try await runner.run(.verifyHead(in: directory))
        guard result.succeeded else { return nil }
        return (String(bytes: result.standardOutput, encoding: .utf8) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    // The driver listing and status are two processes, and a driver can enter the configuration between them, so
    // status also runs over a private common directory whose attributes give no path a filter.
    func status(in directory: URL, pathspec: String = ".") async throws -> [GitStatusRecord] {
        let filters = try await filterDrivers(in: directory)
        let layout = try await layout(in: directory)
        let format = try await repositoryFormat(in: layout.commonDirectory, from: directory)
        let result = try await status(of: layout, pathspec: pathspec, disablingFilters: filters, format: format)
        guard result.succeeded else { throw failure(result) }
        return GitStatusParser.parse(result.standardOutput)
    }

    // From the top level: with GIT_COMMON_DIR set, discovery from a subfolder takes any folder holding a file named
    // HEAD for a bare repository.
    @concurrent
    private func status(
        of layout: GitRepositoryLayout,
        pathspec: String,
        disablingFilters filters: [String],
        format: [GitConfigEntry]
    ) async throws -> GitProcessResult {
        let overlay = try GitCommonDirectoryOverlay.make(over: layout.commonDirectory, format: format)
        defer { overlay.remove() }
        return try await runner.run(.status(
            in: layout.topLevel,
            pathspec: layout.prefix + pathspec,
            disablingFilters: filters,
            commonDirectory: overlay.url
        ))
    }

    private func layout(in directory: URL) async throws -> GitRepositoryLayout {
        let result = try await runner.run(.layout(in: directory))
        guard result.succeeded, let layout = GitRepositoryLayoutParser.parse(result.standardOutput) else {
            throw failure(result)
        }
        return layout
    }

    private func repositoryFormat(in commonDirectory: URL, from directory: URL) async throws -> [GitConfigEntry] {
        let result = try await runner.run(.repositoryFormat(in: commonDirectory, from: directory))
        guard result.succeeded else { throw failure(result) }
        guard result.isComplete else { throw GitProcessError.timedOut }
        return GitConfigListParser.parse(result.standardOutput).filter(GitCommonDirectoryOverlay.carriesFormat)
    }

    // Every scope: the user's own Git LFS driver runs commands the repository's configuration names.
    private func filterDrivers(in directory: URL) async throws -> [String] {
        let result = try await runner.run(.configuration(in: directory))
        guard result.succeeded else { throw failure(result) }
        guard result.isComplete else { throw GitProcessError.timedOut }
        guard let drivers = GitFilterDriverParser.parse(result.standardOutput) else {
            throw GitCommandFailure(
                exitCode: result.exitCode,
                message: String(localized: "This repository defines a Git filter that TablePro cannot switch off.")
            )
        }
        return drivers
    }

    func trackedFiles(in directory: URL) async throws -> [String] {
        let result = try await runner.run(.trackedFiles(in: directory))
        guard result.succeeded else { throw failure(result) }
        return GitOutputTokens.split(result.standardOutput, separator: 0).filter { !$0.isEmpty }
    }

    func history(of fileURL: URL, limit: Int) async throws -> [GitCommitRecord] {
        let result = try await runner.run(.fileHistory(of: fileURL, limit: limit))
        guard result.succeeded else { throw failure(result) }
        return GitLogParser.parse(result.standardOutput)
    }

    func blob(revision: String, path: String, in directory: URL) async throws -> Data {
        let result = try await runner.run(.blob(revision: revision, path: path, in: directory))
        guard result.succeeded else { throw failure(result) }
        return result.standardOutput
    }

    func currentBranch(in directory: URL) async throws -> String? {
        let result = try await runner.run(.currentBranch(in: directory))
        guard result.succeeded else { return nil }
        let name = (String(bytes: result.standardOutput, encoding: .utf8) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        return name.isEmpty ? nil : name
    }

    func upstreamDivergence(in directory: URL) async throws -> GitUpstreamDivergence? {
        let result = try await runner.run(.upstreamDivergence(in: directory))
        guard result.succeeded else { return nil }
        let counts = (String(bytes: result.standardOutput, encoding: .utf8) ?? "")
            .split(whereSeparator: \.isWhitespace)
            .compactMap { Int($0) }
        guard counts.count == 2 else { return nil }
        return GitUpstreamDivergence(ahead: counts[0], behind: counts[1])
    }

    func changedPaths(from oldCommit: String, to newCommit: String, in directory: URL) async throws -> [String] {
        let result = try await runner.run(.changedPaths(from: oldCommit, to: newCommit, in: directory))
        guard result.succeeded else { throw failure(result) }
        return GitOutputTokens.split(result.standardOutput, separator: 0).filter { !$0.isEmpty }
    }

    // Commits the working-tree state of `paths` only and keeps whatever else is staged in the index.
    // `commit --only` reaches every tracked path itself; an untracked one has to be added first.
    func commit(_ paths: [String], adding untrackedPaths: [String] = [], message: String, in directory: URL) async throws {
        guard !paths.isEmpty else { return }
        if !untrackedPaths.isEmpty {
            let staged = try await runner.run(.stage(untrackedPaths, in: directory))
            guard staged.succeeded else { throw writeFailure(staged) }
        }
        let committed = try await runner.run(.commit(paths, message: message, in: directory))
        guard committed.succeeded else { throw writeFailure(committed) }
    }

    func pull(in directory: URL) async throws {
        let result = try await runner.run(.pull(in: directory))
        guard !result.succeeded else { return }
        let failure = writeFailure(result)
        if let divergence = try? await upstreamDivergence(in: directory), divergence.hasDiverged {
            throw GitPullDiverged(output: failure.message)
        }
        throw failure
    }

    func push(in directory: URL) async throws {
        let result = try await runner.run(.push(in: directory))
        guard result.succeeded else { throw writeFailure(result) }
    }

    private func failure(_ result: GitProcessResult) -> GitCommandFailure {
        GitCommandFailure(exitCode: result.exitCode, message: result.errorMessage)
    }

    private func writeFailure(_ result: GitProcessResult) -> GitCommandFailure {
        GitCommandFailure(exitCode: result.exitCode, message: result.combinedOutput)
    }
}
