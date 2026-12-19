import Foundation

// `tp_dm_cancel` is connection-wide, so this decides which work a cancellation reaches. A dropped Swift task stops only
// its own statement: a queued one is dropped before it reaches the socket, only the executing one is interrupted. A
// user's Stop ends the action on the wire: its statement there and every later statement of that action, before it is
// sent. Another action's queued work runs as asked, and a statement that finished keeps its result.
public struct DamengStatementTickets: Sendable {
    public enum Cancellation: Equatable, Sendable {
        // On the wire: only the connection-wide flag reaches it.
        case interruptConnection
        // Never reached the socket: dropped without touching the connection.
        case dropQueued
        // Already finished, or never issued.
        case ignore
    }

    private var nextTicket: UInt64 = 0
    private var nextAction: UInt64 = 0
    // Each live ticket's action; nil for work a Stop leaves alone, such as a COMMIT.
    private var live: [UInt64: UInt64?] = [:]
    private var executing: UInt64?
    private var cancelled: Set<UInt64> = []
    private var liveActions: Set<UInt64> = []
    private var stoppedActions: Set<UInt64> = []
    // For a Stop that lands between two statements of one action.
    private var lastAction: UInt64?

    public init() {}

    public mutating func beginAction() -> UInt64 {
        nextAction &+= 1
        liveActions.insert(nextAction)
        return nextAction
    }

    public mutating func endAction(_ action: UInt64) {
        liveActions.remove(action)
        stoppedActions.remove(action)
        if lastAction == action { lastAction = nil }
    }

    public func isStopped(_ action: UInt64) -> Bool {
        stoppedActions.contains(action)
    }

    public mutating func issue(action: UInt64?) -> UInt64 {
        nextTicket &+= 1
        live[nextTicket] = action
        return nextTicket
    }

    // False when its task was cancelled, its action was stopped, or its connection was retired.
    public mutating func beginExecuting(_ ticket: UInt64) -> Bool {
        guard let action = live[ticket] else { return false }
        if cancelled.remove(ticket) != nil || action.map(stoppedActions.contains) == true {
            live[ticket] = nil
            return false
        }
        executing = ticket
        return true
    }

    public mutating func finishExecuting(_ ticket: UInt64) {
        if let action = live.removeValue(forKey: ticket) { lastAction = action }
        cancelled.remove(ticket)
        if executing == ticket { executing = nil }
    }

    // A user's Stop. True when the connection has to be interrupted: a statement of an action is on the wire.
    public mutating func stop() -> Bool {
        guard let executing else {
            if let lastAction, liveActions.contains(lastAction) { stoppedActions.insert(lastAction) }
            return false
        }
        guard let action = live[executing] ?? nil else { return false }
        stoppedActions.insert(action)
        return true
    }

    public mutating func cancel(_ ticket: UInt64) -> Cancellation {
        if executing == ticket { return .interruptConnection }
        guard live.index(forKey: ticket) != nil, cancelled.insert(ticket).inserted else { return .ignore }
        return .dropQueued
    }

    // A retired connection drops its tickets. Actions outlive it, so a stopped one stays stopped across a rebuild.
    public mutating func reset() {
        live.removeAll()
        cancelled.removeAll()
        executing = nil
        lastAction = nil
    }
}
