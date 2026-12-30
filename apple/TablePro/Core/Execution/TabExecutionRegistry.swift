//
//  TabExecutionRegistry.swift
//  TablePro
//

import Foundation

/// Identity of one execution on one tab.
///
/// Validation is epoch-only and deliberately does not compare the tab's live table, database or
/// schema fields. `resolveTableTabSchemaIfNeeded` rewrites `schemaName` mid-flight whenever the
/// schema could not be resolved when the tab was created, which is the ordinary session-restore and
/// pre-connect path, so a field comparison would discard results that are perfectly valid. The
/// registry invalidates on retarget instead, which is strictly stronger: a claim minted before a
/// retarget is never current after it, whether or not a successor execution ever starts.
internal struct TabExecutionClaim: Hashable, Sendable {
    let tabId: UUID
    let epoch: Int

    /// When the work this claim owns actually started, on a clock that does not move when the
    /// system clock does. Every terminal point needs the elapsed wall time and none of them can
    /// recover it afterwards: the driver-reported execution time excludes queueing and tunnel
    /// setup, and the failure path records zero.
    let startedAt: ContinuousClock.Instant
}

/// Why an execution stopped owning its tab. Required rather than defaulted, so that adding a new
/// way to end one is a compile error at the new call site instead of a silent gap. The parallel
/// hand-maintained list this replaces was already incomplete when it was written.
internal enum ExecutionEndReason: Equatable, Sendable {
    case cancelledByUser
    case supersededNavigation
    case sessionEnded
    case abandoned
}

/// An execution that was ended by something other than its own completion, handed back so the
/// caller can report it. Returned rather than pushed through a callback because the registry is a
/// value type that several coordinators own copies of.
internal struct EndedExecution: Equatable, Sendable {
    internal let tabId: UUID
    internal let startedAt: ContinuousClock.Instant
    internal let reason: ExecutionEndReason
}

/// Per-tab owner of "which navigation owns this tab's execution", shaped after
/// `ConnectionAttemptRegistry` one level down: connection identity becomes tab identity.
///
/// Replaces a per-window generation counter, a stored per-tab `isExecuting` bool, and two task
/// handles that a tab retarget participated in none of. Busy state is derived from membership here,
/// never stored on the tab, because a stored flag is exactly what let a retargeted tab stay busy
/// forever and silently swallow every later navigation.
///
/// The window's chrome derives from it too. A second copy of the same fact lived on
/// `ConnectionToolbarState`, raised and lowered by hand beside each execution and released only
/// behind two ownership checks, so any path that ended an execution without satisfying both left
/// the titlebar, Stop, `Cmd+.` and the disconnect warning describing work that was over (#2342).
internal struct TabExecutionRegistry {
    private struct Entry {
        let epoch: Int
        let startedAt: ContinuousClock.Instant
        /// Whether the work this claim owns has passed its point of no return. Set while a batch's
        /// `COMMIT` is on the wire, and read by `stop` and `isStoppable` alone: a tab close, a
        /// retarget, a supersede and a lost session all end the claim regardless.
        var isUninterruptible = false
        // A tick's read, whose rows are dropped if they would replace anything the user did meanwhile.
        let yieldsToUser: Bool
    }

    private var entries: [UUID: Entry] = [:]
    private var contentEpochs: [UUID: Int] = [:]
    private var unclaimedWork: [UUID: Set<UUID>] = [:]
    private var stoppedEpochs: [UUID: Int] = [:]
    private var lastEpoch: Int = 0

    internal init() {}

    internal mutating func claim(
        _ tabId: UUID,
        startedAt: ContinuousClock.Instant = .now,
        yieldsToUser: Bool = false
    ) -> TabExecutionClaim {
        lastEpoch += 1
        entries[tabId] = Entry(epoch: lastEpoch, startedAt: startedAt, yieldsToUser: yieldsToUser)
        stoppedEpochs.removeValue(forKey: tabId)
        contentEpochs[tabId] = lastEpoch
        return TabExecutionClaim(tabId: tabId, epoch: lastEpoch, startedAt: startedAt)
    }

    /// Identity of what the tab is currently showing, which outlives the claim that produced it.
    /// Background work that augments an already-applied result (exact row count, fetch all) has no
    /// claim of its own to validate, so it captures this and compares before writing back.
    internal func contentEpoch(for tabId: UUID) -> Int {
        contentEpochs[tabId] ?? 0
    }

    internal func isSameContent(_ epoch: Int, for tabId: UUID) -> Bool {
        contentEpoch(for: tabId) == epoch
    }

    /// Only for an execution that is still in flight and has more work to do. An execution that has
    /// finished asks `settle` instead, which answers the same question and releases the tab in one
    /// step: `settle` removes the entry, so `isCurrent` after it is false whether or not the claim
    /// owned anything, and a guard written that way rejects every result it was meant to admit.
    internal func isCurrent(_ claim: TabExecutionClaim) -> Bool {
        entries[claim.tabId]?.epoch == claim.epoch
    }

    /// Identity of what the tab is showing, asked on behalf of the claim that produced it. Work
    /// that outlives its own claim (phase 2, clearing pending edits) has to ask this, because its
    /// claim was settled the moment the result was applied.
    internal func ownsContent(_ claim: TabExecutionClaim) -> Bool {
        isSameContent(claim.epoch, for: claim.tabId)
    }

    /// Retarget, explicit cancel, tab close, teardown. Removing the entry rather than bumping a
    /// counter is what makes "no successor execution ever started" still invalidate, which is
    /// precisely the case the old per-window counter could not represent and the bug walked through.
    internal mutating func invalidate(_ tabId: UUID, reason: ExecutionEndReason) -> EndedExecution? {
        let ended = entries.removeValue(forKey: tabId).map {
            EndedExecution(tabId: tabId, startedAt: $0.startedAt, reason: reason)
        }
        unclaimedWork.removeValue(forKey: tabId)
        stoppedEpochs.removeValue(forKey: tabId)
        lastEpoch += 1
        contentEpochs[tabId] = lastEpoch
        return ended
    }

    internal mutating func invalidateAll(reason: ExecutionEndReason) -> [EndedExecution] {
        let tabIds = Set(entries.keys).union(contentEpochs.keys)
        let ended = entries.map {
            EndedExecution(tabId: $0.key, startedAt: $0.value.startedAt, reason: reason)
        }
        entries.removeAll()
        unclaimedWork.removeAll()
        stoppedEpochs.removeAll()
        for tabId in tabIds {
            lastEpoch += 1
            contentEpochs[tabId] = lastEpoch
        }
        return ended
    }

    /// Marks the claim as past the point where Stop can still take its work back, and answers
    /// whether it still owned the tab.
    ///
    /// The answer and the mark are one call for the same reason `settle` is: asking them separately
    /// is order-dependent, and a Stop between the two questions would be seen by neither. Both this
    /// and `stopAll` run on the main actor, so a Stop lands wholly before this call or wholly after
    /// it. It is deliberately not `@discardableResult`: a caller that marks without reading the
    /// answer commits over a tab it no longer owns.
    internal mutating func enterUninterruptiblePhase(_ claim: TabExecutionClaim) -> Bool {
        guard isCurrent(claim) else { return false }
        entries[claim.tabId]?.isUninterruptible = true
        return true
    }

    /// Puts the claim back within reach of Stop, for a batch that has more statements to run after
    /// a commit its script wrote itself.
    internal mutating func leaveUninterruptiblePhase(_ claim: TabExecutionClaim) {
        guard isCurrent(claim) else { return }
        entries[claim.tabId]?.isUninterruptible = false
    }

    /// What a Stop did, so the caller can act on the one case where the claim outlives it.
    ///
    /// The answer and the release are one call for the same reason `settle` and
    /// `enterUninterruptiblePhase` are: asking whether the claim is uninterruptible and then
    /// stopping it are two reads of a value that decides what the caller does next, and an empty
    /// `ended` cannot tell "nothing was running" from "the claim was kept".
    internal struct StopOutcome: Equatable {
        internal let ended: [EndedExecution]
        /// True when the claim was past its point of no return, so the work it owns is still running
        /// and everything the caller holds for it stays installed.
        internal let keptUninterruptibleClaim: Bool
    }

    /// What the user's Stop does, as against `invalidate(_:reason:)`, which every other end of an
    /// execution still uses.
    ///
    /// Keyed by tab, because Stop acts on the tab the user is looking at. A claim in its
    /// uninterruptible phase is kept, with its content epoch untouched, so the commit that is
    /// already on the wire still settles and still applies its results. Everything else ends exactly
    /// as it did: `invalidate` and `invalidateAll` ignore the mark, so closing the tab, a retarget or
    /// a lost session release it whatever it is doing.
    internal mutating func stop(_ tabId: UUID) -> StopOutcome {
        unclaimedWork.removeValue(forKey: tabId)
        guard entries[tabId]?.isUninterruptible != true else {
            return StopOutcome(ended: [], keptUninterruptibleClaim: true)
        }
        let removed = entries.removeValue(forKey: tabId)
        if let removed {
            // Statements that ran before the Stop can stay on the server, and the run still has to keep them.
            stoppedEpochs[tabId] = removed.epoch
        }
        let ended = removed.map {
            [EndedExecution(tabId: tabId, startedAt: $0.startedAt, reason: .cancelledByUser)]
        } ?? []
        lastEpoch += 1
        contentEpochs[tabId] = lastEpoch
        return StopOutcome(ended: ended, keptUninterruptibleClaim: false)
    }

    // Replacing content mints a new epoch, so work started on the old result after the Stop cannot write over the kept one.
    internal mutating func settleStopped(_ claim: TabExecutionClaim, replacingContent: Bool) -> Bool {
        guard stoppedEpochs[claim.tabId] == claim.epoch else { return false }
        stoppedEpochs.removeValue(forKey: claim.tabId)
        if replacingContent {
            lastEpoch += 1
            contentEpochs[claim.tabId] = lastEpoch
        }
        return true
    }

    /// Work that runs against a tab without owning its result.
    ///
    /// Fetch All is why this exists. `claim` mints a new content epoch, which is the very value the
    /// fetch validates against before writing its rows back, so claiming would discard the result it
    /// runs to extend. It still has to count as busy, or the window reports idle while it works.
    ///
    /// Keyed by tab like everything else here, so `invalidate` and `invalidateAll` release it on the
    /// same terms as a claim. A token tied to nothing could only ever be released by the one
    /// function that minted it, which is the shape this file exists to get rid of.
    internal mutating func beginUnclaimedWork(for tabId: UUID) -> UUID {
        let token = UUID()
        unclaimedWork[tabId, default: []].insert(token)
        return token
    }

    /// Takes no `ExecutionEndReason` because there is nothing to report: this is the completion
    /// path, the counterpart of `settle`, not one of the ways an execution is ended from outside.
    /// Ending a token the registry no longer holds is a no-op, so work unwinding after Stop has
    /// already cleared everything cannot put the window back to busy.
    internal mutating func endUnclaimedWork(_ token: UUID, for tabId: UUID) {
        unclaimedWork[tabId]?.remove(token)
        if unclaimedWork[tabId]?.isEmpty == true {
            unclaimedWork.removeValue(forKey: tabId)
        }
    }

    /// Ends a claim that ran to completion and reports whether it still owned the tab. A claim that
    /// is no longer current settles nothing, so a late result cannot clear the busy state of the
    /// navigation that superseded it.
    ///
    /// The answer and the release are one call on purpose. Asking them separately is
    /// order-dependent, and releasing first makes the check that follows answer "no" forever, which
    /// is how a failed query stopped reporting its error (#2120). The returned value is the
    /// caller's authority to write: `guard settle(claim) else { return }`, with every write below
    /// the guard. It is deliberately not `@discardableResult`.
    ///
    /// `ConnectionAttemptRegistry.finish` is the same idea for connections and keeps the older
    /// void shape, because its completion sites call it last, after validating through a pure read.
    internal mutating func settle(_ claim: TabExecutionClaim) -> Bool {
        guard isCurrent(claim) else { return false }
        entries.removeValue(forKey: claim.tabId)
        return true
    }

    internal func isExecuting(_ tabId: UUID) -> Bool {
        entries[tabId] != nil
    }

    internal func isYielding(_ tabId: UUID) -> Bool {
        entries[tabId]?.yieldsToUser == true
    }

    // Whether the tab's execution refuses edits and other loads: every one but a tick's read does.
    internal func isLocked(_ tabId: UUID) -> Bool {
        isExecuting(tabId) && !isYielding(tabId)
    }

    internal func startedAt(_ tabId: UUID) -> ContinuousClock.Instant? {
        entries[tabId]?.startedAt
    }

    /// One tab's whole answer to "is anything running here", the per-tab counterpart of
    /// `isAnyExecuting`. Work that cannot claim the tab still runs on it: Fetch All extends the
    /// result already on screen, so it registers unclaimed work rather than minting a content epoch
    /// that would discard its own rows. Anything deciding whether a tab is idle asks this;
    /// `isExecuting` answers the narrower question of whether a claim is outstanding.
    internal func isBusy(_ tabId: UUID) -> Bool {
        entries[tabId] != nil || unclaimedWork[tabId] != nil
    }

    /// The window's whole answer to "is anything running here", and the only one.
    ///
    /// The toolbar's indicator, Stop, `Cmd+.` and the disconnect warning all read this rather than
    /// a flag raised and lowered by hand beside each execution. A stored copy is what let the
    /// titlebar report a query that had already ended, recoverable only by pressing Stop (#2342).
    internal var isAnyExecuting: Bool {
        !entries.isEmpty || !unclaimedWork.isEmpty
    }

    /// Whether Stop still has something to act on here. The HIG asks not to offer a cancel that
    /// cannot act, and a batch whose `COMMIT` is on the wire cannot be taken back by anything: a
    /// kill on a commit already waiting on the server is honoured on one engine and ignored on the
    /// next, and closing the tab or disconnecting does not reach it either.
    internal func isStoppable(_ tabId: UUID) -> Bool {
        if unclaimedWork[tabId] != nil { return true }
        guard let entry = entries[tabId] else { return false }
        return !entry.isUninterruptible
    }
}
