//
//  OffscreenResultBudget.swift
//  TablePro
//

import Foundation
import os
import TableProUtilities

// One app-wide budget on the memory results keep off screen (#4556, ADR 0063). Every finished result that is not the one
// on screen in its window's selected tab counts: background tabs, a run's other results, pinned results, across every
// window and connection. When the off-screen total passes the budget the least-recently-shown results spill: the core
// store writes their rows to a file under the caches directory and maps them back read-only, freeing the heap. A
// returning tab reads the rows back with no query, so the #3848 contract holds. Staged edits live in the Swift overlay,
// not the store, so they never spill. A result still filling, already spilled, or holding a value no typed lane keeps
// stays resident.
@MainActor
final class OffscreenResultBudget {
    static let shared = OffscreenResultBudget()

    // Spilling writes rows to disk, so it runs off the main actor, like the reaper's off-main release.
    private let spillQueue = DispatchQueue(label: "com.TablePro.result-spill", qos: .utility)
    // The run of the last reconcile's spills. Cancelled when a newer reconcile supersedes it; held so a test awaits it.
    private(set) var spillTask: Task<Void, Never>?
    // The results on screen right now, read off the main actor by a queued spill right before its write so a result that
    // returned to the screen since it was queued is not spilled out from under the grid. Every reconcile republishes it,
    // and a result switch runs a reconcile, so it is current when the spill checks it.
    nonisolated private let onScreenSnapshot = OSAllocatedUnfairLock<Set<UUID>>(initialState: [])
    // When each result was last on screen, by id. A result never shown is absent and sorts oldest, so it spills first.
    private var lastShown: [UUID: Date] = [:]
    private let budget: UInt64
    private let cacheDirectory: URL?
    private let coordinators: @MainActor () -> [MainContentCoordinator]
    private let clock: () -> Date

    init(
        budget: UInt64 = GridDisplayCacheBudget.offscreenResultBytes(),
        cacheDirectory: URL? = OffscreenResultBudget.defaultCacheDirectory(),
        coordinators: @escaping @MainActor () -> [MainContentCoordinator] = { WindowManager.shared.hostedCoordinators() },
        clock: @escaping () -> Date = Date.init
    ) {
        self.budget = budget
        self.cacheDirectory = cacheDirectory
        self.coordinators = coordinators
        self.clock = clock
    }

    // Walks every window's results and spills the least-recently-shown off-screen ones that put the total over budget.
    // Cheap when under: a sum and a count, no spill. Safe to call on any tab or result switch.
    func reconcile() {
        guard let cacheDirectory else { return }
        let onScreen = onScreenResultIds()
        onScreenSnapshot.withLock { $0 = onScreen }
        var candidates: [(id: UUID, bytes: UInt64, store: StoredResult)] = []
        var present: Set<UUID> = []
        let now = clock()

        for coordinator in coordinators() {
            for tab in coordinator.tabManager.tabs {
                for result in tab.display.resultSets {
                    present.insert(result.id)
                    // A result on screen in any window's selected tab never spills and keeps its stamp fresh.
                    if onScreen.contains(result.id) {
                        lastShown[result.id] = now
                        continue
                    }
                    guard let store = result.tableRows.store, store.isFinished, !store.isSpilled else { continue }
                    candidates.append((id: result.id, bytes: store.heldBytes, store: store))
                }
            }
        }
        lastShown = lastShown.filter { present.contains($0.key) }

        let ids = Self.spillOrder(candidates: candidates.map { ($0.id, $0.bytes) }, budget: budget, lastShown: lastShown)
        guard !ids.isEmpty else { return }
        let wanted = Set(ids)
        let targets = candidates.filter { wanted.contains($0.id) }
        let directory = cacheDirectory.path
        spillTask?.cancel()
        let snapshot = onScreenSnapshot
        let queue = spillQueue
        spillTask = Task { @MainActor [weak self] in
            guard let self else { return }
            for target in targets {
                guard !Task.isCancelled else { return }
                // Skip a result already back on screen so its spill is never queued; the queued block re-checks too.
                guard !self.onScreenResultIds().contains(target.id) else { continue }
                // The write holds the store lock and hits the disk, so it runs off the main actor.
                await withCheckedContinuation { continuation in
                    queue.async {
                        // Re-read on the spill thread right before the write: a result selected since this was queued is
                        // on screen now (a switch republished the snapshot), and spilling it would force an unspill on
                        // its next read. isFinished/!isSpilled catch a result read or spilled by an earlier reconcile.
                        let visible = snapshot.withLock { $0.contains(target.id) }
                        if !visible, target.store.isFinished, !target.store.isSpilled {
                            _ = target.store.spill(toCacheDir: directory)
                        }
                        continuation.resume()
                    }
                }
            }
        }
    }

    // The result on screen in each window's selected tab, which never spills.
    private func onScreenResultIds() -> Set<UUID> {
        var ids: Set<UUID> = []
        for coordinator in coordinators() {
            guard let tab = coordinator.tabManager.selectedTab, let resultId = tab.display.activeResultSetId else {
                continue
            }
            ids.insert(resultId)
        }
        return ids
    }

    // The ids to spill so the off-screen total drops to the budget, least-recently-shown first. Pure, so a test drives it
    // without a window. An unshown result sorts oldest.
    static func spillOrder(
        candidates: [(id: UUID, bytes: UInt64)],
        budget: UInt64,
        lastShown: [UUID: Date]
    ) -> [UUID] {
        var total = candidates.reduce(UInt64(0)) { $0 + $1.bytes }
        guard total > budget else { return [] }
        let ordered = candidates.sorted { (lastShown[$0.id] ?? .distantPast) < (lastShown[$1.id] ?? .distantPast) }
        var ids: [UUID] = []
        for candidate in ordered {
            guard total > budget else { break }
            ids.append(candidate.id)
            total -= min(total, candidate.bytes)
        }
        return ids
    }

    static func defaultCacheDirectory() -> URL? {
        guard let base = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first else { return nil }
        let directory = base
            .appendingPathComponent("com.TablePro", isDirectory: true)
            .appendingPathComponent("ResultSpill", isDirectory: true)
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        return directory
    }
}
