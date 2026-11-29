//
//  PluginStatementTickets.swift
//  TablePro
//

import Foundation

// Stop reaches a statement through the cancellation generation its connection opens on its own queue, and finds
// nothing to cancel before that. A user statement takes a ticket as the driver takes it, so a Stop that lands in
// between holds it back instead. Stop and admission share one lock: a Stop finds the generation open or holds the
// statement back.
nonisolated final class PluginStatementTickets: @unchecked Sendable {
    nonisolated struct Ticket: Sendable {
        fileprivate let number: UInt64
    }

    // Not a `CancellationError` yet, so a driver can first take back what it noted about the statement. `ticketed`
    // turns it into one on the way out.
    nonisolated struct HeldBack: Error {}

    private let lock = NSLock()
    private var issued: UInt64 = 0
    private var stoppedThrough: UInt64 = 0
    private var withdrawn: Set<UInt64> = []

    // Runs one user statement under a ticket the task's cancellation withdraws, so a Stop from either the host's
    // `cancelQuery()` or the task holds the statement back until its connection admits it.
    func ticketed<T>(_ body: (Ticket) async throws -> T) async throws -> T {
        let ticket = issue()
        defer { retire(ticket) }
        do {
            return try await withTaskCancellationHandler {
                try Task.checkCancellation()
                return try await body(ticket)
            } onCancel: { [self] in
                withdraw(ticket)
            }
        } catch is HeldBack {
            throw CancellationError()
        }
    }

    func issue() -> Ticket {
        lock.withLock {
            issued += 1
            return Ticket(number: issued)
        }
    }

    // The task awaiting the statement was cancelled, which the host does before it calls `cancelQuery()`, and sometimes
    // long before when that call goes out from a background queue.
    func withdraw(_ ticket: Ticket) {
        lock.withLock { _ = withdrawn.insert(ticket.number) }
    }

    func retire(_ ticket: Ticket) {
        lock.withLock { _ = withdrawn.remove(ticket.number) }
    }

    // `cancel` runs under the lock, so it only marks what runs; a cancel that needs the network goes out after.
    func stop<T>(cancellingRunning cancel: () -> T) -> T {
        lock.withLock {
            stoppedThrough = issued
            return cancel()
        }
    }

    // A statement without a ticket is the driver's own and is never held back.
    func admit<T>(_ ticket: Ticket?, registering register: () -> T) throws -> T {
        try lock.withLock {
            if let ticket, ticket.number <= stoppedThrough || withdrawn.contains(ticket.number) {
                throw HeldBack()
            }
            return register()
        }
    }
}
