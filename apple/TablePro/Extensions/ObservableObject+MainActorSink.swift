//
//  ObservableObject+MainActorSink.swift
//  TablePro
//

import Combine
import Foundation
import os

internal extension ObservableObject {
    /// Stands in for `withObservationTracking`, which is macOS 14. Two differences the call
    /// sites have to live with, and one this hides.
    ///
    /// `withObservationTracking` woke only for the properties its closure read; this wakes for
    /// any published change on the object, so a caller that needs the old narrowing has to
    /// compare values itself. And `objectWillChange` fires *before* the value lands, which is
    /// why the delivery hops a turn: a callback that reads the new value would otherwise read the
    /// old one. `withObservationTracking` also fired once and had to be re-armed by hand; a sink
    /// stays armed for as long as its cancellable is held.
    ///
    /// A burst of sends in one turn delivers the body once, not once per send: a table open or a
    /// Run writes a tab many times, and the old per-send delivery rebuilt every subscriber that many
    /// times. The hop is a main-actor task, not the `RunLoop.main` scheduler, so the body does not
    /// queue behind event tracking the way a run-loop block does during a drag.
    func onMainActorChange(_ body: @escaping () -> Void) -> AnyCancellable {
        let coalescer = MainActorChangeCoalescer(body)
        let subscription = objectWillChange.sink { _ in coalescer.request() }
        // Cancel on the main actor, where delivery runs, drops a delivery already queued for this
        // turn. A cancel racing from another thread may still let one already-admitted body run, the
        // same window the old `receive(on:).sink` had; every call site holds its token on a
        // main-actor owner, so cancel runs on the main actor and that window stays shut.
        return AnyCancellable {
            coalescer.cancel()
            subscription.cancel()
        }
    }
}

/// One pending body per subscription. `request` is called on whatever thread sent `objectWillChange`;
/// the first of a turn schedules a main-actor task and the rest no-op until it fires. `deliver` is
/// nonisolated but only ever reached from the main-actor task, so the body runs on the main actor,
/// as it did under the old `receive(on: RunLoop.main)`.
private final class MainActorChangeCoalescer: @unchecked Sendable {
    private struct State {
        var scheduled = false
        var cancelled = false
    }

    private let body: () -> Void
    private let state = OSAllocatedUnfairLock(initialState: State())

    init(_ body: @escaping () -> Void) {
        self.body = body
    }

    func request() {
        let shouldSchedule = state.withLock { state -> Bool in
            guard !state.cancelled, !state.scheduled else { return false }
            state.scheduled = true
            return true
        }
        guard shouldSchedule else { return }
        Task { @MainActor in self.deliver() }
    }

    func cancel() {
        state.withLock { $0.cancelled = true }
    }

    private func deliver() {
        // `scheduled` is cleared before the body, so a send from inside it arms the next turn, not
        // this one. A token cancelled on this (main) actor before the task runs drops the body; the
        // lock is released before the body so a reentrant send or cancel from inside it never
        // deadlocks.
        let runBody = state.withLock { state -> Bool in
            state.scheduled = false
            return !state.cancelled
        }
        guard runBody else { return }
        body()
    }
}
