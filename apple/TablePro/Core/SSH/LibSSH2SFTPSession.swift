//
//  LibSSH2SFTPSession.swift
//  TablePro
//

import CLibSSH2
import CryptoKit
import Darwin
import Foundation
import os
import TableProSSHConfig

/// What a remote file looked like at a moment in time.
///
/// SFTP v3 reports mtime in whole seconds and carries no checksum, and a writer that renames a
/// temp file into place hands its own mtime to the target, so this cannot prove a file is
/// unchanged. It is enough to prove one *has* changed, which is the direction that matters before
/// overwriting someone else's data.
struct SFTPFileStat: Equatable, Sendable {
    let size: UInt64
    let modified: Date
    let isDirectory: Bool

    /// The permission bits, for a write-back that has to put them back on the replacement.
    let permissions: Int
}

internal struct SFTPConnectionBudget: Sendable {
    let deadline: ConnectionDeadline
    let endpoint: ConnectionTimeoutEndpoint

    func check(
        at now: ContinuousClock.Instant = .now,
        isCancelled: @Sendable () -> Bool = { false }
    ) throws {
        if isCancelled() { throw SFTPError.cancelled }
        try deadline.check(endpoint: endpoint, at: now)
    }

    func remainingMilliseconds(
        at now: ContinuousClock.Instant = .now,
        isCancelled: @Sendable () -> Bool = { false }
    ) throws -> Int {
        try check(at: now, isCancelled: isCancelled)
        return max(1, deadline.remainingMilliseconds(at: now))
    }

    func prepare(
        session: OpaquePointer,
        isCancelled: @Sendable () -> Bool = { false }
    ) throws {
        libssh2_session_set_timeout(
            session,
            try remainingMilliseconds(isCancelled: isCancelled)
        )
    }

    func prepareForCleanup(session: OpaquePointer) {
        libssh2_session_set_timeout(session, max(1, deadline.remainingMilliseconds))
    }

    var timeoutError: ConnectionTimeoutError {
        deadline.timeoutError(for: endpoint)
    }
}

internal final class SFTPTransportInterrupt: @unchecked Sendable {
    private struct State {
        var action: (@Sendable () -> Void)?
        var isInterrupted = false
    }

    private let state: OSAllocatedUnfairLock<State>

    internal convenience init(socketFD: Int32) {
        self.init {
            Darwin.shutdown(socketFD, SHUT_RDWR)
        }
    }

    internal init(action: @escaping @Sendable () -> Void) {
        state = OSAllocatedUnfairLock(initialState: State(action: action))
    }

    internal var isInterrupted: Bool {
        state.withLock { $0.isInterrupted }
    }

    internal func interrupt() {
        state.withLock { state in
            guard let action = state.action else { return }
            state.action = nil
            state.isInterrupted = true
            action()
        }
    }
}

internal final class SFTPSerialSessionGate: @unchecked Sendable {
    private let queue: DispatchQueue
    private let transportInterrupt: SFTPTransportInterrupt
    private let closed = OSAllocatedUnfairLock(initialState: false)

    internal init(
        queue: DispatchQueue,
        transportInterrupt: SFTPTransportInterrupt
    ) {
        self.queue = queue
        self.transportInterrupt = transportInterrupt
    }

    internal var canBeReused: Bool {
        !closed.withLock { $0 } && !transportInterrupt.isInterrupted
    }

    internal var isInterrupted: Bool {
        transportInterrupt.isInterrupted
    }

    internal func withOpenSession<T>(_ body: () throws -> T) throws -> T {
        try queue.sync {
            guard !closed.withLock({ $0 }) else { throw SFTPError.cancelled }
            return try body()
        }
    }

    @discardableResult
    internal func close(_ cleanup: () -> Void) -> Bool {
        let wasOpen = closed.withLock { isClosed -> Bool in
            let wasOpen = !isClosed
            isClosed = true
            return wasOpen
        }
        guard wasOpen else { return false }

        transportInterrupt.interrupt()
        queue.sync(execute: cleanup)
        return true
    }

    internal func interrupt() {
        transportInterrupt.interrupt()
    }
}

// An authenticated SSH session carrying the SFTP subsystem and nothing else.
//
// A sibling of `LibSSH2Tunnel` rather than a mode of it: a tunnel owns a listening socket and its
// acceptor, both meaningless here. Both types build their session through
// `LibSSH2TunnelFactory.buildAuthenticatedChain`, so SFTP inherits password, public key, agent,
// keyboard-interactive, jump hosts, TOTP and `~/.ssh/config` resolution without restating any of
// it, and tears down through the same `cleanupChain`.
//
// libssh2 is not thread-safe per session, so every call runs on one serial queue.
final class LibSSH2SFTPSession: @unchecked Sendable {
    private static let logger = Logger(subsystem: "com.TablePro", category: "SFTP")

    // libssh2_sftp_read keeps up to four times its buffer in flight (`max_read_ahead` in sftp.c,
    // itself capped at 8 MiB) and returns once some bytes are in, so the buffer sets how much one
    // round trip carries, not how long a read waits. 2 MiB reaches libssh2's cap; 32 KiB is a floor
    // so a tiny or empty file still reads in a normal buffer.
    private static let minimumChunkSize = 32 * 1_024
    private static let maximumChunkSize = 2 * 1_024 * 1_024

    static func chunkSize(forFileSize fileSize: UInt64) -> Int {
        Int(min(max(fileSize, UInt64(minimumChunkSize)), UInt64(maximumChunkSize)))
    }

    private let chain: LibSSH2TunnelFactory.AuthenticatedChain
    private let sftp: OpaquePointer
    private let host: String
    private let timeoutEndpoint: ConnectionTimeoutEndpoint
    private let lifecycle: SFTPSerialSessionGate

    private init(
        chain: LibSSH2TunnelFactory.AuthenticatedChain,
        sftp: OpaquePointer,
        queue: DispatchQueue,
        host: String,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) {
        self.chain = chain
        self.sftp = sftp
        self.host = host
        self.timeoutEndpoint = timeoutEndpoint
        self.lifecycle = SFTPSerialSessionGate(
            queue: queue,
            transportInterrupt: SFTPTransportInterrupt(socketFD: chain.socketFD)
        )
    }

    // MARK: - Lifecycle

    static func open(
        chain resolvedChain: ResolvedSSHChain,
        credentials: SSHTunnelCredentials,
        label: String,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) async throws -> LibSSH2SFTPSession {
        let config = resolvedChain.config
        let endpoint = ConnectionTimeoutEndpoint.remoteFile("\(config.host):\(config.port ?? 22)")
        let attempt = SSHConnectionAttempt(deadline: deadline, endpoint: endpoint)
        let watchdog = attempt.startWatchdog()
        defer {
            watchdog.cancel()
            attempt.finish()
        }

        return try await withTaskCancellationHandler {
            let chain = try await LibSSH2TunnelFactory.buildAuthenticatedChain(
                chain: resolvedChain,
                credentials: credentials,
                queueLabel: "com.TablePro.sftp.hop.\(label)",
                deadline: deadline,
                attempt: attempt
            )

            let queue = DispatchQueue(label: "com.TablePro.sftp.\(label)", qos: .utility)
            // The subsystem start waits on the server, so it runs off the cooperative pool like the sign-in.
            let sftp: OpaquePointer? = try await attempt.runBlocking {
                queue.sync {
                    libssh2_session_set_blocking(chain.session, 1)
                    libssh2_session_set_timeout(chain.session, max(1, deadline.remainingMilliseconds))
                    return libssh2_sftp_init(chain.session)
                }
            }

            do {
                try attempt.check(for: endpoint)
            } catch {
                if let sftp {
                    queue.sync { libssh2_sftp_shutdown(sftp) }
                }
                attempt.finish()
                LibSSH2TunnelFactory.cleanupChain(chain, reason: "SFTP connect timed out")
                throw error
            }

            guard let sftp else {
                attempt.finish()
                LibSSH2TunnelFactory.cleanupChain(chain, reason: "SFTP unavailable")
                throw SFTPError.subsystemUnavailable(config.host)
            }

            attempt.finish()
            Self.logger.info("SFTP subsystem open on \(config.host, privacy: .private(mask: .hash))")
            return LibSSH2SFTPSession(
                chain: chain,
                sftp: sftp,
                queue: queue,
                host: config.host,
                timeoutEndpoint: .remoteFile(chain.timeoutEndpoint.name)
            )
        } onCancel: {
            attempt.cancel()
        }
    }

    func close() {
        let closed = lifecycle.close {
            libssh2_session_set_timeout(chain.session, 1)
            libssh2_sftp_shutdown(sftp)
            LibSSH2TunnelFactory.cleanupChain(chain, reason: "SFTP session closed")
        }
        guard closed else { return }
        Self.logger.info("SFTP session closed for \(self.host, privacy: .private(mask: .hash))")
    }

    func interruptCurrentOperation() {
        lifecycle.interrupt()
    }

    var canBeReused: Bool {
        lifecycle.canBeReused
    }

    // MARK: - Metadata

    func stat(
        _ path: String,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) throws -> SFTPFileStat {
        try run(deadline: deadline) { sftp, budget in
            var attrs = LIBSSH2_SFTP_ATTRIBUTES()
            let rc = libssh2_sftp_stat_ex(
                sftp, path, UInt32(path.utf8.count), LIBSSH2_SFTP_STAT, &attrs
            )
            if rc == LIBSSH2_ERROR_TIMEOUT { throw budget.timeoutError }
            guard rc == 0 else {
                throw SFTPError.fromStatus(
                    libssh2_sftp_last_error(sftp), path: path, detail: "stat failed (\(rc))"
                )
            }
            return SFTPFileStat(
                size: attrs.filesize,
                modified: Date(timeIntervalSince1970: TimeInterval(attrs.mtime)),
                isDirectory: (attrs.permissions & UInt(S_IFMT)) == UInt(S_IFDIR),
                permissions: Int(attrs.permissions & 0o7777)
            )
        }
    }

    /// Whether a path exists, without the caller having to distinguish "absent" from "failed".
    func exists(_ path: String) -> Bool {
        (try? exists(path, deadline: ConnectionDeadline(configuredSeconds: nil))) ?? false
    }

    func exists(_ path: String, deadline: ConnectionDeadline) throws -> Bool {
        do {
            _ = try stat(path, deadline: deadline)
            return true
        } catch SFTPError.noSuchFile {
            return false
        }
    }

    /// Bytes free on the volume holding `path`, or nil when the server does not answer statvfs.
    func freeSpace(atPath path: String) -> UInt64? {
        try? run(deadline: ConnectionDeadline(configuredSeconds: nil)) { sftp, budget in
            var vfs = LIBSSH2_SFTP_STATVFS()
            let rc = libssh2_sftp_statvfs(sftp, path, path.utf8.count, &vfs)
            if rc == LIBSSH2_ERROR_TIMEOUT { throw budget.timeoutError }
            guard rc == 0 else {
                throw SFTPError.transferFailed(path: path, detail: "statvfs unsupported")
            }
            return vfs.f_bsize * vfs.f_bavail
        }
    }

    /// Resolves a path the way the server sees it, which is the only way to expand a leading `~`
    /// or a relative path: SFTP itself does no expansion and rejects a literal `~/x` outright.
    func realPath(
        _ path: String,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) throws -> String {
        try run(deadline: deadline) { sftp, budget in
            var buffer = [Int8](repeating: 0, count: 4_096)
            let rc = libssh2_sftp_symlink_ex(
                sftp, path, UInt32(path.utf8.count), &buffer, UInt32(buffer.count - 1),
                LIBSSH2_SFTP_REALPATH
            )
            if rc == LIBSSH2_ERROR_TIMEOUT { throw budget.timeoutError }
            guard rc > 0 else {
                throw SFTPError.fromStatus(
                    libssh2_sftp_last_error(sftp), path: path, detail: "realpath failed (\(rc))"
                )
            }
            return String(cString: buffer)
        }
    }

    /// Turns whatever the user typed into the path this server sees.
    ///
    /// SFTP performs no expansion of its own: a literal `~/db.sqlite` fails to open, and a relative
    /// path is taken against the login directory. Both are things people type into a path field, so
    /// both resolve here through the server's own realpath rather than by guessing at a home.
    func resolvedPath(
        _ path: String,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) throws -> String {
        let expanded: String
        if path.hasPrefix("~") || !path.hasPrefix("/") {
            let home = try realPath(".", deadline: deadline)
            let relative = path.hasPrefix("~/") ? String(path.dropFirst(2)) : (path == "~" ? "" : path)
            expanded = relative.isEmpty ? home : "\(home)/\(relative)"
        } else {
            expanded = path
        }

        // Canonicalize through the server so a symlink resolves to the file it names. Sidecars sit
        // beside the real database, not beside the link, and a rename onto the link would replace
        // the link itself and leave the database untouched. A path that does not exist yet has no
        // canonical form, and the expanded one is the right answer for it.
        do {
            return try realPath(expanded, deadline: deadline)
        } catch let timeout as ConnectionTimeoutError {
            throw timeout
        } catch SFTPError.cancelled {
            throw SFTPError.cancelled
        } catch let cancellation as CancellationError {
            throw cancellation
        } catch {
            return expanded
        }
    }

    struct DirectoryEntry: Sendable, Identifiable, Hashable {
        let name: String
        let isDirectory: Bool
        let size: UInt64
        var id: String { name }
    }

    func listDirectory(
        _ path: String,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) throws -> [DirectoryEntry] {
        try run(deadline: deadline) { sftp, budget in
            guard let handle = libssh2_sftp_open_ex(
                sftp, path, UInt32(path.utf8.count), 0, 0, LIBSSH2_SFTP_OPENDIR
            ) else {
                if libssh2_session_last_errno(chain.session) == LIBSSH2_ERROR_TIMEOUT {
                    throw budget.timeoutError
                }
                throw SFTPError.fromStatus(
                    libssh2_sftp_last_error(sftp), path: path, detail: "cannot open directory"
                )
            }
            defer {
                budget.prepareForCleanup(session: chain.session)
                libssh2_sftp_close_handle(handle)
            }

            var entries: [DirectoryEntry] = []
            var name = [Int8](repeating: 0, count: 512)
            var longEntry = [Int8](repeating: 0, count: 512)
            var attrs = LIBSSH2_SFTP_ATTRIBUTES()
            while true {
                try budget.prepare(session: chain.session)
                let read = libssh2_sftp_readdir_ex(
                    handle, &name, name.count, &longEntry, longEntry.count, &attrs
                )
                if read == LIBSSH2_ERROR_TIMEOUT { throw budget.timeoutError }
                guard read > 0 else { break }
                let entryName = String(cString: name)
                if entryName != "." && entryName != ".." {
                    entries.append(DirectoryEntry(
                        name: entryName,
                        isDirectory: (attrs.permissions & UInt(S_IFMT)) == UInt(S_IFDIR),
                        size: attrs.filesize
                    ))
                }
                name = [Int8](repeating: 0, count: 512)
                longEntry = [Int8](repeating: 0, count: 512)
            }
            return entries.sorted { lhs, rhs in
                lhs.isDirectory == rhs.isDirectory
                    ? lhs.name.localizedStandardCompare(rhs.name) == .orderedAscending
                    : lhs.isDirectory
            }
        }
    }

    // MARK: - Download

    /// Downloads `remotePath` to `localURL`, returning the SHA-256 of what actually arrived.
    ///
    /// The hash is taken on the way past rather than by re-reading, so verifying a transfer costs
    /// nothing. `progress` reports bytes received against the size reported by stat.
    @discardableResult
    func download(
        remotePath: String,
        to localURL: URL,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil),
        progress: (@Sendable (UInt64, UInt64) -> Void)? = nil,
        isCancelled: @escaping @Sendable () -> Bool = { false }
    ) throws -> (bytes: UInt64, sha256: String) {
        let expected = try stat(remotePath, deadline: deadline)
        guard !expected.isDirectory else { throw SFTPError.notAFile(path: remotePath) }

        FileManager.default.createFile(atPath: localURL.path, contents: nil)
        guard let output = FileHandle(forWritingAtPath: localURL.path) else {
            throw SFTPError.transferFailed(
                path: localURL.path, detail: "cannot write the local working copy"
            )
        }
        var completed = false
        defer {
            try? output.close()
            if !completed {
                try? FileManager.default.removeItem(at: localURL)
            }
        }

        let result = try run(deadline: deadline, isCancelled: isCancelled) { sftp, budget in
            guard let handle = libssh2_sftp_open_ex(
                sftp, remotePath, UInt32(remotePath.utf8.count),
                UInt(LIBSSH2_FXF_READ), 0, LIBSSH2_SFTP_OPENFILE
            ) else {
                if libssh2_session_last_errno(chain.session) == LIBSSH2_ERROR_TIMEOUT {
                    throw budget.timeoutError
                }
                throw SFTPError.fromStatus(
                    libssh2_sftp_last_error(sftp), path: remotePath, detail: "cannot open for reading"
                )
            }
            defer {
                budget.prepareForCleanup(session: chain.session)
                libssh2_sftp_close_handle(handle)
            }

            var hasher = SHA256()
            var buffer = [UInt8](repeating: 0, count: Self.chunkSize(forFileSize: expected.size))
            var received: UInt64 = 0

            while true {
                try budget.prepare(session: chain.session, isCancelled: isCancelled)
                let read = buffer.withUnsafeMutableBytes { raw -> Int in
                    guard let base = raw.baseAddress else { return -1 }
                    return libssh2_sftp_read(handle, base.assumingMemoryBound(to: CChar.self), raw.count)
                }
                if read == 0 { break }
                if read == LIBSSH2_ERROR_TIMEOUT { throw budget.timeoutError }
                guard read > 0 else {
                    throw SFTPError.transferFailed(
                        path: remotePath, detail: "read failed after \(received) bytes (\(read))"
                    )
                }
                let slice = buffer.prefix(read)
                hasher.update(data: slice)
                try output.write(contentsOf: slice)
                received += UInt64(read)
                progress?(received, expected.size)
                try budget.check(isCancelled: isCancelled)
            }

            guard received == expected.size else {
                throw SFTPError.shortTransfer(
                    path: remotePath, received: Int(received), expected: Int(expected.size)
                )
            }

            let digest = hasher.finalize().map { String(format: "%02x", $0) }.joined()
            return (received, digest)
        }
        completed = true
        return result
    }

    /// Deletes a path, reporting nothing.
    ///
    /// The only thing this removes is a snapshot the app asked the server to write for it, on the
    /// cleanup path where the fetch has already succeeded or already failed. A user's database is
    /// never passed here: a remote-file connection is read-only and nothing else writes to the
    /// server at all.
    func remove(
        _ path: String,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) {
        _ = try? run(deadline: deadline) { sftp, _ in
            libssh2_sftp_unlink_ex(sftp, path, UInt32(path.utf8.count))
        }
    }

    // MARK: - Remote commands

    /// Runs a command on the same authenticated session the transfers use.
    ///
    /// One session carries both because the alternative is a second full authentication, which for
    /// a bastion with two-factor means a second prompt. Both go through the same serial queue, so
    /// they never overlap inside libssh2.
    func runRemoteCommand(
        _ command: String,
        deadline: ConnectionDeadline = ConnectionDeadline(configuredSeconds: nil)
    ) throws -> RemoteCommandResult {
        let budget = SFTPConnectionBudget(deadline: deadline, endpoint: timeoutEndpoint)
        let operationIsCancelled: @Sendable () -> Bool = { [lifecycle] in
            lifecycle.isInterrupted
        }
        try budget.check(isCancelled: operationIsCancelled)
        return try lifecycle.withOpenSession {
            do {
                let result = try LibSSH2ExecChannel.runSerialized(
                    command,
                    session: chain.session,
                    budget: budget,
                    isCancelled: operationIsCancelled
                )
                try budget.check(isCancelled: operationIsCancelled)
                return result
            } catch let operationError {
                try budget.check(isCancelled: operationIsCancelled)
                throw operationError
            }
        }
    }

    // MARK: - Private

    private func run<T>(
        deadline: ConnectionDeadline,
        isCancelled: @escaping @Sendable () -> Bool = { false },
        _ body: (OpaquePointer, SFTPConnectionBudget) throws -> T
    ) throws -> T {
        let budget = SFTPConnectionBudget(deadline: deadline, endpoint: timeoutEndpoint)
        let operationIsCancelled: @Sendable () -> Bool = { [lifecycle] in
            isCancelled() || lifecycle.isInterrupted
        }
        try budget.check(isCancelled: operationIsCancelled)
        return try lifecycle.withOpenSession {
            try budget.prepare(session: chain.session, isCancelled: operationIsCancelled)
            do {
                let result = try body(sftp, budget)
                try budget.check(isCancelled: operationIsCancelled)
                return result
            } catch let operationError {
                try budget.check(isCancelled: operationIsCancelled)
                throw operationError
            }
        }
    }
}
