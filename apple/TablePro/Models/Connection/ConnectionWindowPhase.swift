//
//  ConnectionWindowPhase.swift
//  TablePro
//

import Foundation

internal struct ConnectionFailureInfo: Equatable, Sendable {
    internal let title: String?
    internal let message: String
    internal let failureReason: String?
    internal let recoverySuggestion: String?
    /// Kept for Copy Details only, such as the driver's own words under a cause TablePro named.
    internal let details: String?

    internal init(
        title: String? = nil,
        message: String,
        failureReason: String? = nil,
        recoverySuggestion: String? = nil,
        details: String? = nil
    ) {
        self.title = title
        self.message = message
        self.failureReason = failureReason
        self.recoverySuggestion = recoverySuggestion
        self.details = details
    }

    internal var lines: [String] {
        [message, failureReason, recoverySuggestion]
            .compactMap { $0 }
            .filter { !$0.isEmpty }
    }
}

/// Whether a session's driver is worth trusting, which is a different question from whether one is
/// installed.
///
/// `ConnectionSession.driver` is a handle: the app holds it from the moment it is built until
/// something replaces it, and a socket the server closed looks exactly like a working one until a
/// ping asks. So the window used to keep showing rows over a driver a reconnect had already
/// disconnected, for the whole of an outage and permanently after the monitor gave up, while the
/// connections strip painted the failure from the other channel.
///
/// `recovering` is deliberately not a failure. A reconnect that finishes in a few seconds is a blip
/// the user should never see, so the rows, the tabs and the toolbar stay exactly as they were. It
/// becomes `unreachable` once it has been failing long enough that leaving them up is a lie.
internal enum ConnectionLiveness: Equatable, Sendable {
    case live
    case recovering
    case unreachable(ConnectionFailureInfo?)
}

/// Why a session's entry went away, recorded by `DatabaseManager` before it removes the entry. An
/// attempt that never connected and a session that was lost are different events: the first is a
/// failed connect, with the fix its classified error offers, and only the second is a disconnect.
internal enum ConnectionEndReason: Equatable, Sendable {
    case connectFailed(ConnectionFailureInfo, ConnectionRecoveryAction?)
    case sessionLost(ConnectionFailureInfo)

    internal var info: ConnectionFailureInfo {
        switch self {
        case .connectFailed(let info, _), .sessionLost(let info):
            return info
        }
    }

    internal var unavailableReason: ConnectionUnavailableReason {
        switch self {
        case .connectFailed(let info, let action?):
            return .actionRequired(info, action)
        case .connectFailed(let info, nil):
            return .failed(info)
        case .sessionLost(let info):
            return .disconnected(info)
        }
    }
}

// A question the person answered No to before the dial, so the pane names what was not allowed.
internal enum ConnectConsentKind: Equatable, Sendable {
    case localCredential
    case envVarReferences
    case preConnectScript
    case extensions
    // The sheet that lists several of them takes one answer for all.
    case several
}

internal enum ConnectionUnavailableReason: Equatable, Sendable {
    case notConnected
    case cancelled
    case declined(ConnectConsentKind)
    case disconnected(ConnectionFailureInfo?)
    case disconnectedByUser
    case failed(ConnectionFailureInfo)
    case actionRequired(ConnectionFailureInfo, ConnectionRecoveryAction)
}

internal enum ConnectionWindowPhase: Equatable, Sendable {
    case idle
    case connecting
    case connected
    case unavailable(ConnectionUnavailableReason)
    case closing
}

internal enum ConnectionAttemptOutcome: Equatable, Sendable {
    case cancelled
    case declined(ConnectConsentKind)
    case failed(ConnectionFailureInfo)
    case actionRequired(ConnectionFailureInfo, ConnectionRecoveryAction)
}

struct ConnectionRecoveryProgress: Equatable, Sendable {
    static let maxAttempts = 10

    let attempt: Int
    let maxAttempts: Int
    let cause: String?

    init(attempt: Int, maxAttempts: Int = Self.maxAttempts, cause: String?) {
        self.attempt = attempt
        self.maxAttempts = maxAttempts
        self.cause = cause
    }
}
