import AppKit
import Foundation
import os
import TableProSSHTransport

// Runs after the handshake and before authentication, so no credential reaches a server the user has not trusted.
internal enum HostKeyVerifier {
    private static let logger = Logger(subsystem: "com.TablePro", category: "HostKeyVerifier")

    static func verify(
        keyData: Data,
        keyType: String,
        hostname: String,
        port: Int,
        attempt: SSHConnectionAttempt? = nil
    ) async throws {
        let timeoutEndpoint = ConnectionTimeoutEndpoint.tunnel("\(hostname):\(port)")
        try attempt?.check(for: timeoutEndpoint)
        let result = HostKeyStore.shared.verify(
            keyData: keyData,
            keyType: keyType,
            hostname: hostname,
            port: port
        )

        switch result {
        case .trusted:
            logger.debug("Host key trusted for [\(hostname)]:\(port)")
            return

        case .invalidHost(let problem):
            throw SSHTunnelError.tunnelCreationFailed(problem.explanation)

        // Asking would offer a server whose key changed as a new one.
        case .unreadable:
            logger.error("Saved host keys unreadable, refusing [\(hostname)]:\(port)")
            throw SSHTunnelError.tunnelCreationFailed(String(
                format: String(localized: "The SSH host keys saved in %@ could not be read, so this server's key could not be checked."),
                (HostKeyStore.shared.filePath as NSString).abbreviatingWithTildeInPath
            ))

        case .unknown(let fingerprint, let keyType):
            logger.info("Unknown host key for [\(hostname)]:\(port), prompting user")
            let accepted = try await promptUnknownHost(
                hostname: hostname,
                port: port,
                fingerprint: fingerprint,
                keyType: keyType,
                attempt: attempt,
                timeoutEndpoint: timeoutEndpoint
            )
            guard accepted else {
                logger.info("User rejected unknown host key for [\(hostname)]:\(port)")
                throw SSHTunnelError.hostKeyVerificationFailed
            }
            HostKeyStore.shared.trust(
                hostname: hostname,
                port: port,
                key: keyData,
                keyType: keyType
            )

        case .mismatch(let expected, let actual):
            logger.warning("Host key mismatch for [\(hostname)]:\(port)")
            let accepted = try await promptHostKeyMismatch(
                hostname: hostname,
                port: port,
                expected: expected,
                actual: actual,
                attempt: attempt,
                timeoutEndpoint: timeoutEndpoint
            )
            guard accepted else {
                logger.info("User rejected changed host key for [\(hostname)]:\(port)")
                throw SSHTunnelError.hostKeyVerificationFailed
            }
            HostKeyStore.shared.trust(
                hostname: hostname,
                port: port,
                key: keyData,
                keyType: keyType
            )
        }
    }

    static func hostDisplay(hostname: String, port: Int) -> String {
        port == 22 ? hostname : "\(hostname):\(port)"
    }

    // An approval: Return connects to nothing, Escape cancels, and the fingerprint is shown whole and selectable.
    @MainActor
    static func unknownHostAlert(hostname: String, port: Int, fingerprint: String, keyType: String) -> NSAlert {
        let alert = AlertHelper.makeAlert(AlertContent(
            title: String(
                format: String(localized: "Do you want to connect to “%@”?"),
                hostDisplay(hostname: hostname, port: port)
            ),
            message: String(localized: "TablePro can’t verify this server’s identity. Connect only if you expected a new server."),
            kind: .approval(allow: String(localized: "Connect"), decline: String(localized: "Cancel"))
        ))
        alert.accessoryView = AlertHelper.revealedTextAccessory(
            String(format: String(localized: "%1$@ key fingerprint:\n%2$@"), keyType, fingerprint),
            for: alert,
            visibleLines: 3
        )
        return alert
    }

    // A changed key can mean interception, the "unexpected loss" NSAlert keeps the caution badge for; connecting is a
    // loss the person did not choose, so it is red and takes no key.
    @MainActor
    static func changedKeyAlert(hostname: String, port: Int, expected: String, actual: String) -> NSAlert {
        let alert = AlertHelper.makeAlert(AlertContent(
            title: String(
                format: String(localized: "The Identity of “%@” Has Changed"),
                hostDisplay(hostname: hostname, port: port)
            ),
            message: String(
                localized: "Someone may be intercepting the connection, or the server was set up again. Connect only if you know its key changed."
            ),
            kind: .approval(allow: String(localized: "Connect Anyway"), decline: String(localized: "Cancel"), allowIsDestructive: true),
            style: .critical
        ))
        alert.accessoryView = AlertHelper.revealedTextAccessory(
            String(format: String(localized: "Saved fingerprint:\n%1$@\n\nCurrent fingerprint:\n%2$@"), expected, actual),
            for: alert,
            visibleLines: 5
        )
        return alert
    }

    @MainActor
    private static func promptUnknownHost(
        hostname: String,
        port: Int,
        fingerprint: String,
        keyType: String,
        attempt: SSHConnectionAttempt?,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) async throws -> Bool {
        let alert = unknownHostAlert(hostname: hostname, port: port, fingerprint: fingerprint, keyType: keyType)
        if let window = AlertHelper.resolveWindow(nil) {
            return try await runSheet(alert, on: window, attempt: attempt, timeoutEndpoint: timeoutEndpoint)
        }
        return try runModal(alert, attempt: attempt, timeoutEndpoint: timeoutEndpoint)
    }

    @MainActor
    private static func promptHostKeyMismatch(
        hostname: String,
        port: Int,
        expected: String,
        actual: String,
        attempt: SSHConnectionAttempt?,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) async throws -> Bool {
        let alert = changedKeyAlert(hostname: hostname, port: port, expected: expected, actual: actual)
        if let window = AlertHelper.resolveWindow(nil) {
            return try await runSheet(alert, on: window, attempt: attempt, timeoutEndpoint: timeoutEndpoint)
        }
        return try runModal(alert, attempt: attempt, timeoutEndpoint: timeoutEndpoint)
    }

    @MainActor
    private static func runSheet(
        _ alert: NSAlert,
        on window: NSWindow,
        attempt: SSHConnectionAttempt?,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) async throws -> Bool {
        let promptId = try attempt?.registerPrompt(for: timeoutEndpoint) {
            guard alert.window.sheetParent === window else { return }
            window.endSheet(alert.window, returnCode: .abort)
        }
        defer {
            if let promptId {
                attempt?.unregisterPrompt(promptId)
            }
        }

        let accepted = await withCheckedContinuation { continuation in
            alert.beginSheetModal(for: window) { response in
                continuation.resume(returning: response == .alertFirstButtonReturn)
            }
        }
        try attempt?.check(for: timeoutEndpoint)
        return accepted
    }

    @MainActor
    private static func runModal(
        _ alert: NSAlert,
        attempt: SSHConnectionAttempt?,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) throws -> Bool {
        let promptId = try attempt?.registerPrompt(for: timeoutEndpoint) {
            if NSApp.modalWindow === alert.window {
                NSApp.abortModal()
            }
            alert.window.orderOut(nil)
        }
        defer {
            if let promptId {
                attempt?.unregisterPrompt(promptId)
            }
        }

        let accepted = alert.runModal() == .alertFirstButtonReturn
        try attempt?.check(for: timeoutEndpoint)
        return accepted
    }
}
