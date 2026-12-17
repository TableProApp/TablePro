import Foundation
import os
import TableProFFI

// Where a client's credential files live while it runs, one folder each. The core refuses a root another account can
// open, and removes a client's folder when it exits; the sweep takes what a stopped app left.
enum TerminalCredentialRoot {
    // Younger folders may belong to a client another launch of the app is still starting.
    static let sweepAge: UInt64 = 60_000

    private static let logger = Logger(subsystem: "com.TablePro", category: "Terminal")

    static func url(in support: URL = AppStorageEnvironment.shared.supportDirectory) -> URL {
        support.appendingPathComponent("Terminal", isDirectory: true).appendingPathComponent("Credentials", isDirectory: true)
    }

    // Made, or narrowed, to 0700 before each launch.
    static func prepare(at root: URL = url()) throws -> URL {
        let manager = FileManager.default
        try manager.createDirectory(at: root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        try manager.setAttributes([.posixPermissions: 0o700], ofItemAtPath: root.path)
        return root
    }

    static func sweep(at root: URL = url()) async {
        guard FileManager.default.fileExists(atPath: root.path) else { return }
        do {
            let removed = try await terminalSweepCredentials(root: root.path, minAgeMs: sweepAge)
            if removed > 0 {
                logger.info("Removed \(removed, privacy: .public) credential folders a stopped terminal left")
            }
        } catch {
            logger.error("The terminal's credential folders could not be swept: \(error.publicLogShape, privacy: .public)")
        }
    }
}
