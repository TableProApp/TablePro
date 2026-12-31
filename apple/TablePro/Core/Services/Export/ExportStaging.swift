import Foundation
import TableProPluginKit

// A format writes into a folder of its own first, and may write several files. So a failed export leaves the person's
// files as they were, and every file an export would replace is known before one is.
nonisolated struct ExportStaging {
    let url: URL
    private let directory: URL
    private let folder: URL

    @MainActor
    static func write(
        to destination: URL,
        confirmingReplacementOf confirms: ([String]) async -> Bool,
        export: (URL) async throws -> Void
    ) async throws -> [URL] {
        let staging = try ExportStaging(for: destination)
        defer { try? FileManager.default.removeItem(at: staging.directory) }
        do {
            try await export(staging.url)
        } catch PluginExportError.fileWriteFailed(let path) {
            let name = URL(fileURLWithPath: path).lastPathComponent
            throw PluginExportError.fileWriteFailed(staging.folder.appendingPathComponent(name).path)
        }
        let files = try staging.files()
        let replaced = staging.unconfirmedReplacements(by: files)
        if !replaced.isEmpty {
            guard await confirms(replaced) else { throw CancellationError() }
        }
        return try staging.publish(files)
    }

    private init(for destination: URL) throws {
        folder = destination.deletingLastPathComponent()
        // On the volume the export goes to, so publishing is a rename. A link counts as the volume it is on.
        directory = try FileManager.default.url(
            for: .itemReplacementDirectory,
            in: .userDomainMask,
            appropriateFor: destination.resolvingSymlinksInPath().deletingLastPathComponent(),
            create: true
        )
        url = directory.appendingPathComponent(destination.lastPathComponent)
    }

    // Through a link, as `replaceItemAt` refuses to replace one.
    private func target(of file: URL) -> URL {
        folder.appendingPathComponent(file.lastPathComponent).resolvingSymlinksInPath()
    }

    private func files() throws -> [URL] {
        try FileManager.default
            .contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            .sorted { $0.lastPathComponent.localizedStandardCompare($1.lastPathComponent) == .orderedAscending }
    }

    // The save panel already asked about the chosen name.
    private func unconfirmedReplacements(by files: [URL]) -> [String] {
        files
            .filter { $0.lastPathComponent != url.lastPathComponent }
            .filter { FileManager.default.fileExists(atPath: target(of: $0).path) }
            .map(\.lastPathComponent)
    }

    // All of the files or none: a file that can't be put in place puts back what the ones before it replaced.
    private func publish(_ files: [URL]) throws -> [URL] {
        let manager = FileManager.default
        var added: [URL] = []
        var replaced: [(target: URL, backup: URL)] = []
        do {
            for file in files {
                let target = target(of: file)
                guard manager.fileExists(atPath: target.path) else {
                    try manager.moveItem(at: file, to: target)
                    added.append(target)
                    continue
                }
                let backup = target.deletingLastPathComponent().appendingPathComponent(".\(UUID().uuidString).backup")
                // Noted first, as a replacement that fails halfway can leave the older file as its backup.
                replaced.append((target, backup))
                _ = try manager.replaceItemAt(
                    target, withItemAt: file, backupItemName: backup.lastPathComponent, options: .withoutDeletingBackupItem
                )
            }
        } catch {
            for target in added { try? manager.removeItem(at: target) }
            let stranded = replaced.filter { !putBack($0.backup, to: $0.target) }
            guard stranded.isEmpty else { throw ExportRestoreFailure(files: stranded, underlying: error) }
            throw error
        }
        for entry in replaced { try? manager.removeItem(at: entry.backup) }
        return files.map { folder.appendingPathComponent($0.lastPathComponent) }
    }

    private func putBack(_ backup: URL, to target: URL) -> Bool {
        // With no backup the older file never moved, unless the drive is gone and nothing is there either.
        guard FileManager.default.fileExists(atPath: backup.path) else {
            return FileManager.default.fileExists(atPath: target.path)
        }
        return (try? FileManager.default.replaceItemAt(target, withItemAt: backup)) != nil
    }
}

nonisolated struct ExportRestoreFailure: LocalizedError {
    let files: [(target: URL, backup: URL)]
    let underlying: any Error

    var errorDescription: String? {
        let names = files.map { "\($0.target.lastPathComponent) (\($0.backup.lastPathComponent))" }
        return String(
            format: String(localized: """
                %1$@ These older files could not be put back. Each may be in the same folder under the hidden name \
                after it: %2$@
                """),
            underlying.localizedDescription,
            names.joined(separator: ", ")
        )
    }
}
