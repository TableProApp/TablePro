import Foundation

// A format writes into a folder of its own first, and may write several files. So a failed export leaves the person's
// files as they were, and every file an export would replace is known before one is.
nonisolated struct ExportStaging {
    let url: URL
    private let directory: URL
    private let destination: URL

    @MainActor
    static func write(
        to destination: URL,
        confirmingReplacementOf confirms: ([String]) async -> Bool,
        export: (URL) async throws -> Void
    ) async throws -> [URL] {
        let staging = try ExportStaging(for: destination)
        defer { try? FileManager.default.removeItem(at: staging.directory) }
        try await export(staging.url)
        let files = try staging.files()
        let replaced = staging.unconfirmedReplacements(by: files)
        if !replaced.isEmpty {
            guard await confirms(replaced) else { throw CancellationError() }
        }
        return try staging.publish(files)
    }

    private init(for destination: URL) throws {
        self.destination = destination
        // On the volume the export goes to, so publishing is a rename.
        directory = try FileManager.default.url(
            for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: destination, create: true
        )
        url = directory.appendingPathComponent(destination.lastPathComponent)
    }

    private func target(of file: URL) -> URL {
        destination.deletingLastPathComponent().appendingPathComponent(file.lastPathComponent)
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
        var published: [(target: URL, backup: URL?)] = []
        do {
            for file in files {
                let target = target(of: file)
                guard manager.fileExists(atPath: target.path) else {
                    try manager.moveItem(at: file, to: target)
                    published.append((target, nil))
                    continue
                }
                let backup = target.deletingLastPathComponent().appendingPathComponent(".\(UUID().uuidString).backup")
                _ = try manager.replaceItemAt(
                    target, withItemAt: file, backupItemName: backup.lastPathComponent, options: .withoutDeletingBackupItem
                )
                published.append((target, backup))
            }
        } catch {
            for entry in published.reversed() {
                if let backup = entry.backup {
                    _ = try? manager.replaceItemAt(entry.target, withItemAt: backup)
                } else {
                    try? manager.removeItem(at: entry.target)
                }
            }
            throw error
        }
        for case let backup? in published.map(\.backup) {
            try? manager.removeItem(at: backup)
        }
        return published.map(\.target)
    }
}
