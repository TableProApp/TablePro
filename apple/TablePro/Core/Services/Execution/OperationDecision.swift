//
//  OperationDecision.swift
//  TablePro
//

import Foundation

internal struct OperationReceipt: Sendable, Equatable {
    let connectionId: UUID
    let kind: OperationKind
    let effectiveWrite: Bool
    let grantedAt: Date
    fileprivate let token: UUID

    init(connectionId: UUID, kind: OperationKind, effectiveWrite: Bool, grantedAt: Date, token: UUID) {
        self.connectionId = connectionId
        self.kind = kind
        self.effectiveWrite = effectiveWrite
        self.grantedAt = grantedAt
        self.token = token
    }
}

// Only the gate knows whether the user answered Cancel, which a caller keeps quiet about, or a rule refused.
internal enum OperationDenialCause: Sendable, Equatable {
    case policy
    // Safe Mode's Read-Only level, which the user can change; the query editor offers the level picker for it.
    case readOnly
    case cancelledByUser
}

internal enum OperationDecision: Sendable {
    case authorized(OperationReceipt)
    case denied(reason: String, cause: OperationDenialCause = .policy)
}

internal extension OperationDecision {
    var isAuthorized: Bool {
        if case .authorized = self {
            return true
        }
        return false
    }

    var deniedReason: String? {
        if case .denied(let reason, _) = self {
            return reason
        }
        return nil
    }

    var denialError: ExecutionGateError? {
        guard case .denied(let reason, let cause) = self else { return nil }
        switch cause {
        case .policy, .readOnly:
            return .denied(reason)
        case .cancelledByUser:
            return .cancelledByUser(reason)
        }
    }
}

internal enum ExecutionGateError: LocalizedError {
    case denied(String)
    case cancelledByUser(String)

    var errorDescription: String? {
        switch self {
        case .denied(let reason), .cancelledByUser(let reason):
            return reason
        }
    }
}
