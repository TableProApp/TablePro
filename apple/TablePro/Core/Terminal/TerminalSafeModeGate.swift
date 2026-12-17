import Foundation
import TableProPluginKit

// Safe Mode's answer for a terminal that can write anything: a connection's client, or a shell on its SSH server. Asked
// as one write, and again whenever the level it answered at has changed since.
@MainActor
struct TerminalSafeModeGate {
    let decide: (OperationRequest) async -> OperationDecision
    let level: @MainActor (UUID) -> SafeModeLevel

    // The level the gate decided at, read before it asks, as the gate reads it.
    func authorize(_ title: String, note: String? = nil, on connection: DatabaseConnection) async throws -> SafeModeLevel {
        let level = level(connection.id)
        let decision = await decide(OperationRequest(
            connectionId: connection.id,
            databaseType: connection.type,
            sql: nil,
            kind: .writeQuery,
            caller: .userInterface,
            capabilities: .interactiveUser,
            operationDescription: title,
            note: note
        ))
        switch decision {
        case .authorized:
            return level
        case .denied(_, .cancelledByUser):
            throw TerminalLaunchFailure.cancelled
        case .denied(let reason, let cause):
            throw TerminalLaunchFailure.denied(reason: reason, readOnly: cause == .readOnly)
        }
    }

    func reconfirm(
        _ approved: SafeModeLevel,
        _ title: String,
        note: String? = nil,
        on connection: DatabaseConnection,
        stillWanted: @MainActor () -> Bool
    ) async throws -> SafeModeLevel {
        var answered = approved
        while level(connection.id) != answered {
            guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
            answered = try await authorize(title, note: note, on: connection)
            guard stillWanted() else { throw TerminalLaunchFailure.cancelled }
        }
        return answered
    }
}
